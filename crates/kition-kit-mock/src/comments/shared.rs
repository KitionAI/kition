// Copied from kition-sdk crates/kition-kit-mock/src/comments/shared.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `KITION_KIT_MOCK_COMMENTS=shared` (with `KITION_KIT_MOCK_ORDER=list`): a document of two shapes,
//! `circle` and `square`, with the comment commands of every kit ([`kition_kit::comments`]) and
//! `shape.delete { id }`, so the contract of the seven commands runs against a kit's process.
//! `KITION_KIT_MOCK_COMMENT_ROLE=<file>` names a file that holds what the person may do with comments
//! (`edit`, `comment` or `view`; `edit` without the file), read at each command.
//! `KITION_KIT_MOCK_COMMENT_MENTIONS=1`: its comments keep whom they mention.
use std::sync::{Arc, LazyLock};

use kition_kdm::comment::{
    COMMENT_MENTIONS_FIELD_JSON, COMMENT_THREAD_TOOL_ID_JSON, COMMENT_THREAD_TYPE_JSON, COMMENT_TOOL_ID_JSON, COMMENT_TYPE_JSON, CommentAnchor,
};
use kition_kdm::{ActorId, DocId, KdmError, KdmState, ObjectId, Origin, Schema, Tx, UndoScope};
use kition_kit::comments::{self, Anchors, Caller, Role};
use kition_kit::session::KitError;
use serde_json::{Map, Value, json};

use crate::tracks::Edited;

pub static SHARED: LazyLock<bool> = LazyLock::new(|| std::env::var("KITION_KIT_MOCK_COMMENTS").is_ok_and(|mode| mode == "shared"));
static SCHEMA: LazyLock<String> = LazyLock::new(|| {
    let typed = |def: &str, tool: &str| {
        let mut def: Value = serde_json::from_str(def).unwrap();
        def["toolId"] = serde_json::from_str(tool).unwrap();
        def
    };
    let mut comment = typed(COMMENT_TYPE_JSON, COMMENT_TOOL_ID_JSON);
    if std::env::var_os("KITION_KIT_MOCK_COMMENT_MENTIONS").is_some() {
        comment["fields"]["mentions"] = serde_json::from_str(COMMENT_MENTIONS_FIELD_JSON).unwrap();
    }
    json!({ "kdm": 1, "kit": "kit.mock", "schemaVersion": 1, "root": "Page", "types": {
        "Page": { "fields": {} },
        "Shape": { "fields": { "name": { "kind": "string" } } },
        "CommentThread": typed(COMMENT_THREAD_TYPE_JSON, COMMENT_THREAD_TOOL_ID_JSON),
        "Comment": comment
    } })
    .to_string()
});

/// Anchors on the shapes, by id.
struct Shapes;

impl Anchors for Shapes {
    fn schema(&self) -> Value {
        json!({ "type": "object", "x-khp-type": "kdm.CommentAnchor", "properties": { "ids": { "type": "array", "items": { "type": "string" }, "required": true } } })
    }

    fn notation(&self) -> String {
        "{ ids: [shape id] }".to_owned()
    }

    fn check(&self, tx: &Tx<'_>, value: &Value) -> Result<CommentAnchor, KitError> {
        let ids: Vec<String> = value["ids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        if ids.is_empty() || !ids.iter().all(|id| tx.exists(&ObjectId::from_string(id.clone()))) {
            return Err(KitError::new(format!("invalid-params: `anchor` is {}, of shapes of the document", self.notation())));
        }
        Ok(CommentAnchor { ids, ..CommentAnchor::default() })
    }
}

pub fn schema() -> &'static str {
    &SCHEMA
}

/// The document of `text`, what [`super::text_of`] wrote; a new one for no text.
pub fn build(text: &str) -> Result<KdmState, String> {
    let schema = Arc::new(Schema::parse(schema()).map_err(|error| error.to_string())?);
    if !text.trim().is_empty() {
        let bytes: Vec<u8> = serde_json::from_str(text).map_err(|error| error.to_string())?;
        return KdmState::load(schema, &bytes, ActorId::random()).map_err(|error| error.to_string());
    }
    KdmState::create_with(schema, DocId::new(), ActorId::random(), &Origin::system("open"), |tx| {
        tx.create("Page", Map::new())?;
        for name in ["circle", "square"] {
            tx.create_with_id("Shape", &ObjectId::from_string(name), Map::from_iter([("name".to_owned(), json!(name))]))?;
        }
        Ok(())
    })
    .map(|(kdm_state, ())| kdm_state)
    .map_err(|error| error.to_string())
}

/// What the person may do with comments now.
fn role() -> Role {
    let named = std::env::var_os("KITION_KIT_MOCK_COMMENT_ROLE").and_then(|file| std::fs::read_to_string(file).ok());
    named.and_then(|role| Role::parse(role.trim())).unwrap_or(Role::Edit)
}

/// `comment.list`, with `orphaned` on a thread none of whose shapes is left.
fn list(kdm_state: &KdmState, params: &Value) -> Result<Value, String> {
    let mut listed = comments::list(kdm_state, params).map_err(|error| error.to_string())?;
    for thread in listed["threads"].as_array_mut().into_iter().flatten() {
        let there = |id: &Value| id.as_str().is_some_and(|id| kdm_state.exists(&ObjectId::from_string(id)));
        if !thread["anchor"]["ids"].as_array().is_some_and(|ids| ids.iter().any(there)) {
            thread["orphaned"] = json!(true);
        }
    }
    Ok(listed)
}

/// What a call depends on: what Kition states of a comment write for every kit.
pub fn under(command: &str, params: &Map<String, Value>) -> Option<Value> {
    comments::with_premise(command, &Value::Object(params.clone()), None).and_then(|under| serde_json::to_value(under).ok())
}

pub fn edit(kdm_state: &mut KdmState, command: &str, params: &Map<String, Value>, origin: &Origin) -> Result<Edited, String> {
    let done = |result: Value| Ok(Edited { result: Some(result), changed: true, selection: None });
    let params = Value::Object(params.clone());
    match command {
        "comment.list" => Ok(Edited { result: Some(list(kdm_state, &params)?), changed: false, selection: None }),
        "edit.undo" => {
            let undone = kdm_state.undo_in(UndoScope::of(origin.kind).unwrap_or(UndoScope::Person)).map_err(|error| error.to_string())?;
            if undone.is_done() { done(json!({})) } else { Err("nothing to undo".to_owned()) }
        }
        "shape.delete" => {
            let shape = ObjectId::from_string(params["id"].as_str().unwrap_or_default());
            kdm_state.transact(origin, |tx| tx.delete(&shape)).map_err(|error| error.to_string())?;
            done(json!({}))
        }
        write if comments::WRITES.contains(&write) => {
            let caller = Caller::serving(origin, role(), None);
            // The transaction fails with an error of the object model: what the command said is kept.
            let mut refused = None;
            let ran = kdm_state.transact(origin, |tx| {
                comments::write(tx, write, &params, &caller, &Shapes).map_err(|error| {
                    refused = Some(error.to_string());
                    KdmError::NotFound(write.to_owned())
                })
            });
            ran.map_err(|error| refused.unwrap_or_else(|| error.to_string())).and_then(done)
        }
        other => Err(format!("unknown command `{other}`")),
    }
}

pub fn commands() -> Vec<(&'static str, &'static str, bool, Value)> {
    let shared = comments::commands(&Shapes);
    let shared = comments::COMMANDS.iter().filter_map(|id| {
        let command = shared.iter().find(|command| command.id == *id)?;
        let takes = command.schema.as_ref()?.as_object()?;
        let required: Vec<&String> = takes.iter().filter(|(_, param)| param["required"] == true).map(|(key, _)| key).collect();
        let properties: Map<String, Value> = takes.iter().map(|(key, param)| (key.clone(), json!({ "description": param["description"] }))).collect();
        Some((*id, "A comment command of every kit", command.mutates, json!({ "type": "object", "required": required, "properties": properties })))
    });
    let delete = json!({ "type": "object", "required": ["id"], "properties": { "id": { "type": "string" } } });
    shared.chain([("shape.delete", "Delete a shape", true, delete)]).collect()
}
