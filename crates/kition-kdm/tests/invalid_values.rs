// Copied from kition-sdk crates/kition-kdm/tests/invalid_values.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Rule M31a of `KitModel`: what a document stores that its schema does not allow is told
//! ([`KdmState::invalid_values`]), and nothing else changes: the file opens, saves the same bytes,
//! and what the schema does not declare is kept without a word (C9).

use std::sync::Arc;

use kition_kdm::conformance::{ViolationKind, published_shared_types, validate_content};
use kition_kdm::live_port::LiveRequest;
use kition_kdm::{ActorId, InvalidValue, InvalidValues, KdmState, ObjectId, Origin, Schema, UndoScope, Version};
use serde_json::{Value, json};

const DOC: &str = "0193a5c4-0000-7000-8000-000000000001";
const HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

fn schema() -> Arc<Schema> {
    Arc::new(
        Schema::parse(
            &json!({
                "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "Doc",
                "types": {
                    "Doc": { "fields": {
                        "title": { "kind": "string" },
                        "items": { "kind": "list", "of": "Clip" },
                        "layers": { "kind": "tree", "of": "Clip" },
                        "threads": { "kind": "list", "of": "CommentThread" },
                        "settings": { "kind": "map", "entries": { "volume": { "kind": "number", "optional": true } }, "prefixes": { "tag:": { "kind": "string" } } },
                        "open": { "kind": "json", "sample": false }
                    } },
                    "Clip": { "fields": {
                        "speed": { "kind": "number", "minimum": 0.25, "maximum": 4 },
                        "count": { "kind": "integer" },
                        "hidden": { "kind": "boolean" },
                        "mode": { "kind": "enum", "values": ["cut", "fade"] },
                        "picture": { "kind": "json", "type": "kdm.AssetRef" },
                        "margin": { "kind": "json", "members": { "left": { "unit": "pt" }, "right": { "unit": "pt", "optional": true } } },
                        "stops": { "kind": "json", "items": { "members": { "at": { "minimum": 0 } } } },
                        "body": { "kind": "text", "marks": { "size": { "expand": "after", "unit": "pt" }, "bold": { "expand": "after", "kind": "boolean" } } }
                    } },
                    "CommentThread": { "fields": {
                        "anchor": { "kind": "json", "type": "kdm.CommentAnchor" },
                        "resolved": { "kind": "boolean" },
                        "comments": { "kind": "list", "of": "Comment" }
                    } },
                    "Comment": { "fields": {
                        "author": { "kind": "string" },
                        "name": { "kind": "string" },
                        "body": { "kind": "text" },
                        "created": { "kind": "string" },
                        "mentions": { "kind": "json", "type": "kdm.CommentMentions", "optional": true }
                    } }
                }
            })
            .to_string(),
        )
        .unwrap(),
    )
}

/// The content bytes of `objects`.
fn content(objects: &Value) -> Vec<u8> {
    let mut lines: Vec<String> = objects.as_object().unwrap().iter().map(|(id, object)| format!("\"{id}\":{object}")).collect();
    lines.sort();
    format!("{{\"kdm\":1,\"kit\":\"kit.t\",\"docId\":\"{DOC}\",\"schemaVersion\":1,\"objects\":{{\n{}\n}}}}\n", lines.join(",\n")).into_bytes()
}

fn open(objects: &Value) -> KdmState {
    KdmState::load_content(schema(), &content(objects), ActorId::random()).unwrap()
}

/// What is told of each value: `<object> <path>: <stored>: <reason>`.
fn told(found: &InvalidValues) -> Vec<String> {
    let id = |target: &Value| target.as_str().map_or_else(|| target.to_string(), str::to_owned);
    found.listed.iter().map(|value: &InvalidValue| format!("{} {}: {}: {}", id(&value.target), value.path, value.stored, value.reason)).collect()
}

#[test]
fn every_kind_of_stored_value_the_schema_does_not_allow_is_told() {
    let objects = json!({
        "doc": { "$type": "Doc", "items": ["a"], "settings": { "tag:x": 4, "volume": "loud" }, "title": 12 },
        "a": {
            "$type": "Clip", "body": [{ "insert": "x", "attributes": { "size": "big" } }], "count": 2.5, "hidden": "yes", "margin": { "right": "1" },
            "mode": "wipe", "picture": { "hash": "short" }, "speed": "fast", "stops": [{ "at": 1 }, { "at": -1 }]
        }
    });
    let kdm_state = open(&objects);
    let found = kdm_state.invalid_values(100);
    assert_eq!(found.more, 0);
    let told = told(&found);
    for line in [
        "a body[0].attributes.size: \"big\": expects a number, not a string",
        "a count: 2.5: expects an integer, not a number",
        "a hidden: \"yes\": expects a boolean, not a string",
        "a margin: {\"right\":\"1\"}: needs `left`",
        "a margin.right: \"1\": expects a number, not a string",
        "a mode: \"wipe\": is `wipe`, not one of `cut`, `fade`",
        "a speed: \"fast\": expects a number, not a string",
        "a stops[1].at: -1: is -1, not at least 0",
        "doc settings.tag:x: 4: expects a string, not a number",
        "doc settings.volume: \"loud\": expects a number, not a string",
        "doc title: 12: expects a string, not a number",
    ] {
        assert!(told.iter().any(|told| told.starts_with(line)), "{line} is not told in {told:#?}");
    }
    assert!(told.iter().any(|told| told.starts_with("a picture")), "{told:#?}");
    let places: Vec<(&str, &str)> = found.listed.iter().map(|value| (value.target.as_str().unwrap_or_default(), value.path.as_str())).collect();
    assert!(places.is_sorted(), "by object, field and path: {told:#?}");

    // A number outside the field's limits: the limits are told.
    let fast = open(&json!({ "a": { "$type": "Clip", "speed": 9 } })).invalid_values(100);
    assert_eq!(fast.listed[0].reason, "expects a number, at least 0.25 and at most 4");
}

/// Opening is as it was: the file is taken and saves the same bytes, before and after the check.
#[test]
fn an_invalid_value_opens_and_saves_the_same_bytes() {
    let bytes = content(&json!({ "a": { "$type": "Clip", "later": 1, "speed": "fast" }, "b": { "$type": "Later", "speed": "fast" } }));
    let kdm_state = KdmState::load_content(schema(), &bytes, ActorId::random()).unwrap();
    let version = kdm_state.version();
    assert_eq!(kdm_state.content_snapshot().unwrap(), bytes);
    assert_eq!(told(&kdm_state.invalid_values(100)), ["a speed: \"fast\": expects a number, not a string"]);
    assert_eq!((kdm_state.content_snapshot().unwrap(), kdm_state.version()), (bytes, version));
}

/// A type, a field and a mark the schema does not declare are kept and are no fault (C9); nor is a
/// field left out, nor what the schema leaves open.
#[test]
fn what_the_schema_does_not_declare_is_no_fault() {
    let objects = json!({
        "doc": { "$type": "Doc", "items": ["a"], "layers": [[0, "a"]], "open": { "any": [1, "x"] }, "settings": { "volume": 0.5 } },
        "a": { "$type": "Clip", "body": [{ "insert": "x", "attributes": { "bold": true, "glow": 3 } }], "glow": "strong", "speed": 1 },
        "b": { "$type": "Later", "hidden": "yes" }
    });
    let kdm_state = open(&objects);
    assert_eq!(kdm_state.invalid_values(100), InvalidValues { kit: "kit.t".into(), ..InvalidValues::default() });
    // The conformance check still reports them, by their kind.
    let found = validate_content(&schema(), published_shared_types().unwrap(), &json!({ "objects": objects }));
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(found.iter().all(|violation| violation.kind == ViolationKind::Undeclared), "{found:#?}");
}

/// The shared comment reader (`kition_kdm::comment::threads`) keeps answering, a bad author as
/// empty and a bad `resolved` as open; the values it reads so are told here.
#[test]
fn a_comment_value_the_shared_reader_takes_as_empty_is_told() {
    let kdm_state = open(&json!({
        "doc": { "$type": "Doc", "threads": ["t"] },
        "t": { "$type": "CommentThread", "anchor": { "kind": "document" }, "comments": ["c"], "resolved": "yes" },
        "c": { "$type": "Comment", "author": 7, "body": "Look", "created": "2026-12-22T00:00:00Z", "mentions": { "principal": "bob" }, "name": "Ann" }
    }));
    let threads = kition_kdm::comment::threads(&kdm_state).unwrap();
    assert_eq!((threads.len(), threads[0].resolved, threads[0].comments[0].author.as_str()), (1, false, ""));
    let found = kdm_state.invalid_values(100);
    for expected in ["c author: 7: ", "c mentions: {\"principal\":\"bob\"}: ", "t resolved: \"yes\": "] {
        assert!(told(&found).iter().any(|told| told.starts_with(expected)), "{expected} is not told in {:#?}", told(&found));
    }
}

#[test]
fn the_list_is_bounded_and_says_how_many_more_there_are() {
    let objects: serde_json::Map<String, Value> =
        (0..50).map(|n| (format!("c{n:02}"), json!({ "$type": "Clip", "hidden": 1, "speed": "fast" }))).collect();
    let kdm_state = open(&Value::Object(objects));
    let found = kdm_state.invalid_values(7);
    assert_eq!((found.listed.len(), found.more), (7, 93));
    assert_eq!(found.listed[..], kdm_state.invalid_values(100).listed[..7]);
    let long = open(&json!({ "a": { "$type": "Clip", "speed": "x".repeat(500) } })).invalid_values(1);
    assert!(long.listed[0].stored.len() < 100 && long.listed[0].stored.ends_with("..."), "{}", long.listed[0].stored);
}

/// An open document's kit answers them through its export of changes, as every live request goes.
#[test]
fn a_live_port_answers_them_through_the_export() {
    let kdm_state = open(&json!({ "a": { "$type": "Clip", "speed": "fast" } }));
    let bytes = LiveRequest::InvalidValues(20)
        .through(|key| kdm_state.export_changes(&Version::decode(key).unwrap()).map_err(|error| error.to_string()), str::to_owned)
        .unwrap();
    assert_eq!(serde_json::from_slice::<InvalidValues>(&bytes).unwrap(), kdm_state.invalid_values(20));
    assert!(LiveRequest::InvalidValues(20).through(|_| Ok::<_, String>(()), str::to_owned).is_err(), "a kit that does not forward it is told");
}

/// The object is named as the kit's tools name it (OM9): by its tool id, a number where the type's
/// are; a part without one by its holder's and the way to it.
#[test]
fn a_value_is_named_by_the_tool_id_of_its_object() {
    let schema = Schema::parse(
        &json!({
            "kdm": 1, "kit": "kit.t", "schemaVersion": 1, "root": "Doc",
            "types": {
                "Doc": { "fields": { "blocks": { "kind": "list", "of": "Block" }, "shapes": { "kind": "list", "of": "Shape" }, "loose": { "kind": "string" } } },
                "Block": { "toolId": { "field": "number" }, "fields": { "number": { "kind": "integer", "readOnly": true }, "align": { "kind": "enum", "values": ["left"] } } },
                "Shape": { "toolId": { "field": "number", "prefix": "shape:" }, "fields": { "number": { "kind": "integer", "readOnly": true }, "runs": { "kind": "list", "of": "Run" } } },
                "Run": { "fields": { "size": { "kind": "number" }, "fill": { "kind": "json", "members": { "color": { "format": "rgb" } } } } }
            }
        })
        .to_string(),
    )
    .unwrap();
    let bytes = content(&json!({
        "doc": { "$type": "Doc", "blocks": ["b"], "loose": 1, "shapes": ["s"] },
        "b": { "$type": "Block", "align": "middle", "number": 4 },
        "s": { "$type": "Shape", "number": 9, "runs": ["r0", "r1"] },
        "r0": { "$type": "Run", "size": 12 },
        "r1": { "$type": "Run", "fill": { "color": "red" }, "size": "big" }
    }));
    let kdm_state = KdmState::load_content(Arc::new(schema), &bytes, ActorId::random()).unwrap();
    let found = kdm_state.invalid_values(100);
    let at: Vec<(Value, &str)> = found.listed.iter().map(|value| (value.target.clone(), value.path.as_str())).collect();
    assert_eq!(at, [(json!(4), "align"), (json!("doc"), "loose"), (json!("shape:9"), "runs.1.fill.color"), (json!("shape:9"), "runs.1.size")]);
}

/// The answer after any change (an edit, an object made or deleted, undo, redo, changes taken
/// back, changes imported) is that of the same state read afresh.
#[test]
fn the_answer_follows_every_change() {
    let mut kdm_state = open(&json!({
        "doc": { "$type": "Doc", "items": ["a", "b"], "settings": { "volume": "loud" } },
        "a": { "$type": "Clip", "hidden": "yes", "speed": "fast" },
        "b": { "$type": "Clip", "picture": { "hash": HASH }, "speed": "slow" }
    }));
    let mut peer = KdmState::load(schema(), &kdm_state.snapshot().unwrap(), ActorId::random()).unwrap();
    let ids = |text: &str| ObjectId::from_string(text);
    let check = |kdm_state: &KdmState, count: usize, when: &str| {
        let fresh = KdmState::load_content(schema(), &kdm_state.content_snapshot().unwrap(), ActorId::random()).unwrap();
        assert_eq!(kdm_state.invalid_values(2), fresh.invalid_values(2), "{when}");
        let all = kdm_state.invalid_values(100);
        assert_eq!(all, fresh.invalid_values(100), "{when}");
        assert_eq!(all.listed.iter().filter(|value| !value.path.starts_with("picture")).count(), count, "{when}: {all:#?}");
    };
    check(&kdm_state, 4, "opened");
    let opened = kdm_state.version();
    let person = Origin::person("ann");
    kdm_state.transact(&person, |tx| tx.set(&ids("a"), "speed", json!(2))).unwrap();
    check(&kdm_state, 3, "a value written again");
    kdm_state.transact(&person, |tx| tx.map_set(&ids("doc"), "settings", "volume", json!(1))).unwrap();
    check(&kdm_state, 2, "an entry written again");
    kdm_state.transact(&person, |tx| tx.delete(&ids("b"))).unwrap();
    check(&kdm_state, 1, "an object deleted");
    for (undo, count) in [(true, 2), (true, 3), (false, 2), (true, 3), (true, 4)] {
        if undo { kdm_state.undo_in(UndoScope::Person) } else { kdm_state.redo_in(UndoScope::Person) }.unwrap();
        check(&kdm_state, count, "undo or redo");
    }
    kdm_state.transact(&person, |tx| tx.set(&ids("a"), "hidden", json!(true))).unwrap();
    check(&kdm_state, 3, "before taking back");
    kdm_state.take_back_to(&opened).unwrap();
    // Another change takes the number of one that is gone.
    kdm_state.transact(&person, |tx| tx.set(&ids("b"), "speed", json!(1))).unwrap();
    check(&kdm_state, 3, "taken back, then edited");
    assert_eq!(peer.invalid_values(100).listed.len(), kdm_state.invalid_values(100).listed.len() + 1);
    peer.import_changes(&kdm_state.export_changes(&peer.version()).unwrap()).unwrap();
    check(&peer, 3, "changes imported");
}
