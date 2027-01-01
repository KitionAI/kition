// Copied from kition-sdk crates/kition-kdm/tests/comment_batches.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Comments in object-model batches (rule OM8, KitCommon CM-C12): a batch reads them, and only the
//! comment commands write them, which check who may.

use std::sync::Arc;

use kition_kdm::batch::{self, BatchErrorCode, KdmStateTarget};
use kition_kdm::comment::{COMMENT_THREAD_TOOL_ID_JSON, COMMENT_TOOL_ID_JSON};
use kition_kdm::{ActorId, DocId, KdmState, ObjectId, Origin, Schema};
use serde_json::{Map, Value, json};

/// A document with a page, and a list of threads at its root. `own` is what the kit's schema declares
/// for the comment types.
fn document(own: Value) -> KdmState {
    let typed = |mut def: Value, tool: &str| {
        def.as_object_mut().unwrap().extend(own.as_object().unwrap().clone());
        def["toolId"] = serde_json::from_str(tool).unwrap();
        def
    };
    let schema = json!({ "kdm": 1, "kit": "kit.test", "schemaVersion": 1, "root": "Doc", "types": {
        "Doc": { "fields": {
            "pages": { "kind": "list", "of": "Page" },
            "threads": { "kind": "list", "of": "CommentThread" },
            "first": { "kind": "ref", "of": "CommentThread", "optional": true }
        }, "batchOps": { "*": { "direct": true } } },
        "Page": { "fields": { "title": { "kind": "string", "optional": true } } },
        "CommentThread": typed(json!({ "fields": {
            "anchor": { "kind": "json" }, "resolved": { "kind": "boolean", "optional": true }, "comments": { "kind": "list", "of": "Comment" }
        } }), COMMENT_THREAD_TOOL_ID_JSON),
        "Comment": typed(json!({ "fields": { "author": { "kind": "string" }, "body": { "kind": "text" } } }), COMMENT_TOOL_ID_JSON)
    } });
    let schema = Arc::new(Schema::parse(&schema.to_string()).unwrap());
    let (kdm_state, ()) = KdmState::create_with(schema, DocId::new(), ActorId::from_u64(1).unwrap(), &Origin::system("open"), |tx| {
        let named = |id: &str| ObjectId::from_string(id);
        let root = tx.create_with_id("Doc", &named("doc"), Map::new())?;
        let page = tx.create_with_id("Page", &named("page"), Map::new())?;
        tx.list_insert(&root, "pages", 0, &page)?;
        for (at, thread) in ["t1", "t2"].into_iter().enumerate() {
            let anchor = Map::from_iter([("anchor".to_owned(), json!({ "ids": ["page"] }))]);
            let thread = tx.create_with_id("CommentThread", &named(thread), anchor)?;
            tx.list_insert(&root, "threads", at, &thread)?;
            for (at, comment) in ["a", "b"].into_iter().enumerate() {
                let id = named(&format!("{}{comment}", thread.as_str()));
                let comment = tx.create_with_id("Comment", &id, Map::from_iter([("author".to_owned(), json!("person:ann"))]))?;
                tx.text_insert(&comment, "body", 0, "Words")?;
                tx.list_insert(&thread, "comments", at, &comment)?;
            }
        }
        Ok(())
    })
    .unwrap();
    kdm_state
}

/// Every way a batch could write a comment is refused as `read-only`, with the commands that write
/// one, and leaves the document as it was; whatever a kit's schema declares for the comment types.
#[test]
fn a_batch_writes_no_comment_and_no_list_of_them() {
    for own in [json!({}), json!({ "readOnly": true }), json!({ "batchOps": { "*": { "direct": true } } })] {
        for ops in [
            json!([{ "op": "text.set", "target": "comment:t1a", "field": "body", "text": "Other words" }]),
            json!([{ "op": "text.insert", "target": "comment:t1a", "field": "body", "index": 0, "text": "Other " }]),
            json!([{ "op": "text.delete", "target": "comment:t1a", "field": "body", "index": 0, "count": 1 }]),
            json!([{ "op": "set", "target": "comment:t1a", "field": "author", "value": "person:bob" }]),
            json!([{ "op": "set", "target": "thread:t1", "field": "resolved", "value": true }]),
            json!([{ "op": "set", "target": "thread:t1", "field": "anchor", "value": { "ids": ["doc"] } }]),
            json!([{ "op": "set", "target": "thread:t1", "field": "anchor.ids", "value": ["doc"] }]),
            json!([{ "op": "create", "type": "CommentThread", "fields": { "anchor": { "ids": ["page"] } } }]),
            json!([{ "op": "create", "type": "CommentThread", "in": "root.threads", "at": 0, "fields": { "anchor": { "ids": ["page"] } } }]),
            json!([{ "op": "create", "type": "Comment", "in": "thread:t1.comments", "fields": { "author": "person:bob" } }]),
            json!([{ "op": "list.insert", "target": "thread:t1", "field": "comments", "index": 0, "item": "comment:t2a" }]),
            json!([{ "op": "list.move", "target": "thread:t1", "field": "comments", "from": 0, "to": 2 }]),
            json!([{ "op": "list.remove", "target": "thread:t1", "field": "comments", "index": 0 }]),
            json!([{ "op": "list.insert", "target": "root", "field": "threads", "index": 0, "item": "thread:t1" }]),
            json!([{ "op": "list.move", "target": "root", "field": "threads", "from": 0, "to": 2 }]),
            json!([{ "op": "list.remove", "target": "root", "field": "threads", "index": 0 }]),
            json!([{ "op": "delete", "target": "comment:t1a" }]),
            json!([{ "op": "delete", "target": "thread:t1" }]),
        ] {
            let mut kdm_state = document(own.clone());
            let before = kdm_state.content_snapshot().unwrap();
            let error = batch::run(&mut KdmStateTarget(&mut kdm_state), &json!({ "ops": ops })).expect_err(&format!("{own} {ops}"));
            assert_eq!((error.code, error.index), (BatchErrorCode::ReadOnly, Some(0)), "{own} {ops}: {error}");
            for command in ["comment.add", "comment.reply", "comment.edit", "comment.resolve", "comment.move", "comment.delete"] {
                assert!(error.message.contains(&format!("`{command}`")), "{own} {ops}: {error}");
            }
            assert_eq!(kdm_state.content_snapshot().unwrap(), before, "{own} {ops}");
        }
    }
}

/// `model.describe` tells the same, and what is no comment is written as before: a page a thread is on
/// is deleted, and a field that only names a thread is set.
#[test]
fn a_batch_reads_comments_and_writes_the_rest() {
    let mut kdm_state = document(json!({ "batchOps": { "*": { "direct": true } } }));
    let types = batch::describe(&kdm_state)["types"].clone();
    for ty in ["CommentThread", "Comment"] {
        assert_eq!((&types[ty]["readOnly"], types[ty].get("batchOps")), (&json!(true), None), "{}", types[ty]);
    }
    let fields = &types["Doc"]["fields"];
    assert_eq!((&fields["threads"]["readOnly"], fields["pages"].get("readOnly"), fields["first"].get("readOnly")), (&json!(true), None, None));
    assert_eq!(types["Doc"]["batchOps"], json!({ "*": { "direct": true } }));

    let request = json!({
        "ops": [{ "op": "set", "target": "root", "field": "first", "value": "thread:t2" }, { "op": "delete", "target": "page" }],
        "load": [{ "target": "thread:t1", "fields": ["resolved", "comments"] }, { "target": "comment:t1a", "fields": ["body"] }]
    });
    let answer = batch::run(&mut KdmStateTarget(&mut kdm_state), &request).unwrap();
    assert_eq!(answer["loaded"][1]["fields"]["body"], "Words", "{answer}");
    assert!(!kdm_state.exists(&ObjectId::from_string("page")) && kdm_state.exists(&ObjectId::from_string("t1")));
}
