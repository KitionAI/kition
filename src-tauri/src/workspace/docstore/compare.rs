//! Two states of one document compared, for the version history: what a
//! version changed (the checkpoint before it to it) and what changed since (it
//! to the last saved state).
//!
//! A state is the snapshot a kit wrote, read as Kit Data Model state JSON
//! (`{ kdm, kit, docId, version, schemaVersion, objects }`), and the two are
//! compared object by object (`kition_kdm::diff::diff_states`): created,
//! changed, moved and deleted objects with their field edits, and each changed
//! text-like field's plain text before and after (`texts`). Both states come
//! from one KDM state of the document, whose object ids stay the same from one
//! write to the next, so the objects pair by id; nothing here knows any kit's
//! schema. A snapshot that is not such a state (a kit that writes another
//! encoding) fails with `DOCUMENT_STATE_NOT_COMPARABLE`.

use std::io;
use std::path::Path;

use kition_kdm::diff::diff_states;
use serde_json::{Value, json};

use super::history::{self, CHECKPOINT_NOT_FOUND};
use super::{Access, entry, entry_dir, prepare};
use crate::request::Request;
use crate::workspace::guarded::GuardedWrites;

/// The side of a comparison that names the document's last saved state
/// (`state.bin`) instead of a checkpoint.
pub const CURRENT: &str = "current";
/// The error of a snapshot that is not Kit Data Model state JSON.
pub const NOT_COMPARABLE: &str = "DOCUMENT_STATE_NOT_COMPARABLE";
/// The error of `current` when the store holds no saved state of the document.
pub const NO_SAVED_STATE: &str = "DOCUMENT_STATE_NOT_SAVED";

fn state_json(bytes: &[u8]) -> io::Result<Value> {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .filter(|state| state.get("objects").is_some_and(Value::is_object))
        .ok_or_else(|| io::Error::other(NOT_COMPARABLE))
}

/// What changed from `before` to `after`, two snapshots of one document (no
/// `before`: from an empty document, so every object is created), as
/// `{ created, changed, moved, deleted, texts }`.
pub fn compare_states(before: Option<&[u8]>, after: &[u8]) -> io::Result<Value> {
    let before = match before {
        Some(bytes) => state_json(bytes)?,
        None => json!({ "objects": {} }),
    };
    let after = state_json(after)?;
    Ok(diff_states(&before, &after).to_json())
}

/// The snapshot one side names: a checkpoint's, or the last saved one.
fn side_snapshot(root: &Path, dir: &Path, file_id: &str, side: &str) -> io::Result<Vec<u8>> {
    if side == CURRENT {
        return entry::read(root, dir, file_id)?
            .map(|entry| entry.snapshot)
            .ok_or_else(|| io::Error::other(NO_SAVED_STATE));
    }
    let Some(checkpoint) = history::find(root, dir, side)? else {
        return Err(io::Error::other(CHECKPOINT_NOT_FOUND));
    };
    history::read_state(root, dir, &checkpoint)?
        .ok_or_else(|| io::Error::other(format!("the store lost checkpoint {side}'s state")))
}

/// `{ file_id, before, after, expected_root? }` to the comparison of two states
/// of the document: `before` and `after` each a checkpoint id or `"current"`
/// (the last saved state); `before` null or absent compares from an empty
/// document. An unknown checkpoint fails with `DOCUMENT_CHECKPOINT_NOT_FOUND`.
pub fn request(
    root: &Path,
    locks: &GuardedWrites,
    _access: Access,
    request: &Request,
) -> io::Result<Value> {
    prepare(root, request)?;
    let file_id = request.str("file_id");
    let dir = entry_dir(root, &file_id)?;
    let before = request.string("before");
    let after = request
        .string("after")
        .unwrap_or_else(|| CURRENT.to_owned());
    let (before, after) = locks.exclusive(&dir, || {
        let before = match &before {
            Some(side) => Some(side_snapshot(root, &dir, &file_id, side)?),
            None => None,
        };
        Ok((before, side_snapshot(root, &dir, &file_id, &after)?))
    })?;
    compare_states(before.as_deref(), &after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::docstore::write_entry_request;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as BASE64;

    const DOC: &str = "0199c2a4-7b3e-7cde-8f00-1234567890ab";

    fn ok<T>(result: io::Result<T>) -> T {
        result.unwrap_or_else(|err| panic!("{err}"))
    }

    fn state(objects: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "kdm": 1, "kit": "kit.example", "docId": DOC, "version": { "lineage": "l", "seq": 1 },
            "schemaVersion": 1, "objects": objects,
        }))
        .unwrap_or_default()
    }

    fn first() -> Vec<u8> {
        state(json!({
            "root": { "$type": "Doc", "title": "Plan", "blocks": ["a", "b"] },
            "a": { "$type": "Paragraph", "text": "one\ntwo", "level": 0 },
            "b": { "$type": "Paragraph", "text": "gone", "level": 0 },
        }))
    }

    fn second() -> Vec<u8> {
        state(json!({
            "root": { "$type": "Doc", "title": "Plan", "blocks": ["a", "c"] },
            "a": { "$type": "Paragraph", "text": "one\nthree", "level": 1 },
            "c": { "$type": "Paragraph", "text": "new", "level": 0 },
        }))
    }

    fn ids(diff: &Value, list: &str) -> Vec<String> {
        diff[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|change| change["id"].as_str().map(str::to_owned))
            .collect()
    }

    #[test]
    fn compares_two_states_object_by_object() {
        let diff = ok(compare_states(Some(&first()), &second()));
        assert_eq!(ids(&diff, "created"), ["c"]);
        assert_eq!(ids(&diff, "deleted"), ["b"]);
        assert!(ids(&diff, "changed").contains(&"a".to_owned()));
        let changed_a = diff["changed"]
            .as_array()
            .and_then(|changed| changed.iter().find(|change| change["id"] == "a"))
            .cloned()
            .unwrap_or_default();
        assert_eq!(changed_a["type"], "Paragraph");
        let level = changed_a["edits"]
            .as_array()
            .and_then(|edits| edits.iter().find(|edit| edit["field"] == "level"))
            .cloned()
            .unwrap_or_default();
        assert_eq!(
            (level["before"].clone(), level["after"].clone()),
            (json!(0), json!(1))
        );
        let texts = diff["texts"].as_array().cloned().unwrap_or_default();
        assert!(texts.contains(
            &json!({ "id": "a", "field": "text", "before": "one\ntwo", "after": "one\nthree" })
        ));
    }

    #[test]
    fn compares_from_an_empty_document_and_refuses_other_encodings() {
        let diff = ok(compare_states(None, &first()));
        assert_eq!(ids(&diff, "created"), ["a", "b", "root"]);
        assert!(ids(&diff, "deleted").is_empty());
        let refused = compare_states(Some(b"\x00binary"), &first());
        assert_eq!(
            refused.err().map(|err| err.to_string()).unwrap_or_default(),
            NOT_COMPARABLE
        );
    }

    #[test]
    fn compares_a_checkpoint_with_the_last_saved_state() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = dir.path().join("workspace");
        std::fs::create_dir_all(&root).unwrap_or_else(|err| panic!("{err}"));
        let locks = GuardedWrites::default();
        let meta =
            json!({ "fileId": DOC, "kit": "kit.example", "path": "a.example", "fileStamp": "v1" });
        let save = |snapshot: &[u8], version: &str| {
            ok(write_entry_request(
                &root,
                &locks,
                Access::Writer,
                &Request::new(Some(json!({
                    "file_id": DOC, "meta": meta, "snapshot_base64": BASE64.encode(snapshot),
                    "version": version, "checkpoint": { "origin": "save" },
                }))),
            ))
        };
        let saved = save(&first(), "Cgs=");
        save(&second(), "DA0=");
        let checkpoint = saved["checkpoint"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let compare =
            |body: Value| request(&root, &locks, Access::Writer, &Request::new(Some(body)));
        let diff = ok(compare(
            json!({ "file_id": DOC, "before": checkpoint, "after": CURRENT }),
        ));
        assert_eq!(ids(&diff, "created"), ["c"]);
        assert_eq!(ids(&diff, "deleted"), ["b"]);
        let missing = compare(json!({ "file_id": DOC, "before": "nope", "after": CURRENT }));
        assert_eq!(
            missing.err().map(|err| err.to_string()).unwrap_or_default(),
            CHECKPOINT_NOT_FOUND
        );
    }
}
