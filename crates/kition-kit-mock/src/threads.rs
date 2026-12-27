// Copied from kition-sdk crates/kition-kit-mock/src/threads.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Comment threads of a text document, for hosts that keep a document's comments part
//! (`KITION_KIT_MOCK_THREADS=1`): the command `comment.add` (`body`) adds a thread, `comment.list`
//! answers the threads (`{ threads }`, the shape `kition-comments/1` takes), and
//! `model.reconcileComments` (`{ documentId, part }`) brings a stored part in, the part deciding
//! which threads exist (a `home` part). Each thread is kept as a tag of the note's object model
//! whose `name` is the thread's JSON, so the threads travel with the document's KDM state (a
//! draft's fork and merge). `KITION_KIT_MOCK_THREADS=fail-list` lists none: `comment.list` fails,
//! as a kit whose listing breaks does; `fail-list:<file>` fails while that file exists, and
//! `refuse:<file>` fails `model.reconcileComments` while that file exists. `0` is a kit without
//! comments, whatever it edits: `comment.list` is no command of it.
use std::sync::LazyLock;

use kition_kdm::batch;
use kition_kdm::{KdmState, Origin};
use serde_json::{Map, Value, json};

static MODE: LazyLock<String> = LazyLock::new(|| std::env::var("KITION_KIT_MOCK_THREADS").unwrap_or_default());

/// Whether documents keep comment threads.
pub fn on() -> bool {
    matches!(MODE.trim(), "1" | "fail-list") || fails_while("fail-list:").is_some() || fails_while("refuse:").is_some()
}

/// Whether the kit has no comments at all.
pub fn never() -> bool {
    MODE.trim() == "0"
}

/// The file whose presence makes what `mode` names fail.
fn fails_while(mode: &str) -> Option<&'static std::path::Path> {
    MODE.trim().strip_prefix(mode).map(std::path::Path::new)
}

fn internal(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// The threads the document holds.
pub fn list(kdm_state: &KdmState) -> Result<Value, String> {
    if MODE.trim() == "fail-list" || fails_while("fail-list:").is_some_and(std::path::Path::exists) {
        return Err("the comments could not be listed".to_owned());
    }
    Ok(json!({ "threads": list_all(kdm_state)? }))
}

/// Replaces the document's threads with `threads`, as one change of `origin`.
fn replace(kdm_state: &mut KdmState, threads: &[Value], origin: &Origin) -> Result<(), String> {
    let root = batch::root_id(kdm_state).ok_or("no root")?;
    let tags = kdm_state.list(&root, "tags").map_err(internal)?;
    let is_thread: Vec<bool> = tags
        .iter()
        .map(|tag| {
            let name = kdm_state.get(tag, "name").unwrap_or(Value::Null);
            name.as_str().and_then(|name| serde_json::from_str::<Value>(name).ok()).is_some_and(|thread| thread.get("comments").is_some())
        })
        .collect();
    kdm_state
        .transact(origin, |tx| {
            for (index, tag) in tags.iter().enumerate().rev() {
                if is_thread[index] {
                    tx.list_remove(&root, "tags", index)?;
                    tx.delete(tag)?;
                }
            }
            let kept = is_thread.iter().filter(|thread| !**thread).count();
            for (offset, thread) in threads.iter().enumerate() {
                let tag = tx.create("Tag", Map::from_iter([("name".to_owned(), json!(thread.to_string()))]))?;
                tx.list_insert(&root, "tags", kept + offset, &tag)?;
            }
            Ok(())
        })
        .map_err(internal)?;
    Ok(())
}

/// `comment.add`: a thread with one comment, `body`, by `u_agent`.
pub fn add(kdm_state: &mut KdmState, body: &str, origin: &Origin) -> Result<(), String> {
    let mut threads = list_all(kdm_state)?;
    let n = threads.len() + 1;
    threads.push(json!({
        "id": format!("thread:t{n}"),
        "anchor": { "page": "p1" },
        "resolved": false,
        "comments": [{ "id": format!("comment:c{n}"), "author": "u_agent", "body": body }]
    }));
    replace(kdm_state, &threads, origin)
}

/// The threads whatever the mode (`comment.add` adds to them).
fn list_all(kdm_state: &KdmState) -> Result<Vec<Value>, String> {
    let root = batch::root_id(kdm_state).ok_or("no root")?;
    let mut threads = Vec::new();
    for tag in kdm_state.list(&root, "tags").map_err(internal)? {
        let name = kdm_state.get(&tag, "name").map_err(internal)?;
        if let Some(thread) =
            name.as_str().and_then(|name| serde_json::from_str::<Value>(name).ok()).filter(|thread| thread.get("comments").is_some())
        {
            threads.push(thread);
        }
    }
    Ok(threads)
}

/// `model.reconcileComments`: the part's threads are the document's. Nothing changes when they are.
pub fn reconcile(kdm_state: &mut KdmState, part: &Value) -> Result<(), String> {
    if fails_while("refuse:").is_some_and(std::path::Path::exists) {
        return Err("the comments could not be brought in".to_owned());
    }
    let threads = part.get("threads").and_then(Value::as_array).ok_or("the part has no threads")?;
    if list_all(kdm_state)? == *threads {
        return Ok(());
    }
    replace(kdm_state, threads, &Origin::system("comments"))
}
