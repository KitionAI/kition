// Copied from kition-sdk crates/kition-kits/src/tools/carried.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What a change carries with it that is no stored change: a parent's move
//! carries its descendants in world space, a layer's shift its keys in comp time. The kit answers
//! it (`model.carried`, `KitDocument::carried`), asked once per change set for the objects the set
//! names as changed or moved; each answer goes on the object's change as `carries: { count, what }`,
//! which receipts, `others` and the journal keep. A place whose kit answers `covers` with the field
//! `carries` has such an object asked about too (its move may move what is under the place).
//! The same answer may name, in `gone`, changed objects the change left in the object model but
//! no longer shown on their own (a paragraph merged into another); their changes are marked
//! `gone: true`, and the guard refuses a write holding one by id as `deleted`.

use serde_json::{Map, Value, json};

use crate::manager::{Caller, KitManager};

fn id_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// Adds `carries` to the changes of `changes` the kit says carry something, and `gone` to those
/// it says are no longer shown on their own. A kit that does not answer `model.carried` leaves the
/// set as it is.
pub(crate) async fn mark(kits: &KitManager, kit_id: &str, document_id: &str, changes: &mut Value) {
    mark_from(kits, super::receipts::Source::Kit { kit_id, document_id }, changes).await;
}

pub(crate) async fn mark_from(kits: &KitManager, source: super::receipts::Source<'_>, changes: &mut Value) {
    let mut ids: Vec<String> = Vec::new();
    for list in ["changed", "moved"] {
        for item in changes[list].as_array().into_iter().flatten() {
            if let Some(id) = id_text(&item["id"])
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
    }
    if ids.is_empty() {
        return;
    }
    let mut params = Map::new();
    params.insert("ids".into(), json!(ids));
    params.insert(
        "changes".into(),
        Value::Array(["changed", "moved"].iter().flat_map(|list| changes[*list].as_array().into_iter().flatten().cloned()).collect()),
    );
    let answer = match source {
        super::receipts::Source::Kit { kit_id, document_id } => kits.model(Caller::Agent, kit_id, document_id, "model.carried", params).await.ok(),
        super::receipts::Source::Editor(document) if document.can("premises") => {
            kits.bridge().call(document, "premise", json!({"method":"carried","params":params})).await.ok()
        }
        super::receipts::Source::Editor(_) => None,
    };
    let Some(answer) = answer else { return };
    mark_gone(changes, &answer);
    for found in answer["objects"].as_array().into_iter().flatten() {
        let (Some(id), Some(carries)) = (id_text(&found["id"]), found.get("carries").filter(|carries| carries.is_object())) else { continue };
        let mut placed = false;
        for list in ["changed", "moved"] {
            for item in changes.get_mut(list).and_then(Value::as_array_mut).into_iter().flatten() {
                if id_text(&item["id"]).as_deref() == Some(id.as_str()) && !placed {
                    item["carries"] = carries.clone();
                    placed = true;
                }
            }
        }
    }
}

/// Marks `gone: true` on the changes of the changed objects `answer` names in `gone`: the kit says
/// the change left them in the object model but no longer shown on their own, and the guard
/// refuses a write that holds one by id as `deleted`.
fn mark_gone(changes: &mut Value, answer: &Value) {
    for id in answer["gone"].as_array().into_iter().flatten().filter_map(id_text) {
        for item in changes.get_mut("changed").and_then(Value::as_array_mut).into_iter().flatten() {
            if id_text(&item["id"]).as_deref() == Some(id.as_str()) {
                item["gone"] = json!(true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the changed objects the kit names in `gone` are marked; an answer without `gone`
    /// (every kit that does not tell it) leaves the set as it was.
    #[test]
    fn the_changes_a_kit_names_gone_are_marked_gone() {
        let set = json!({ "created": [], "changed": [{ "id": "para:1", "fields": ["text"] }, { "id": "para:2", "fields": ["text"] }], "moved": [], "deleted": [] });
        let mut marked = set.clone();
        mark_gone(&mut marked, &json!({ "objects": [], "gone": ["para:2"] }));
        assert_eq!(marked["changed"][0], set["changed"][0]);
        assert_eq!(marked["changed"][1]["gone"], json!(true));
        let mut untouched = set.clone();
        mark_gone(&mut untouched, &json!({ "objects": [] }));
        assert_eq!(untouched, set);
    }
}
