//! What opens for a workspace file that an earlier editor wrote: its copy for the editor of today,
//! with the version history (`kition_workspace::earlier_design`). The file itself, its data in the
//! document store and its history stay as they are.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use kition_document_store::{Access, DocumentStore, HISTORY_FORMAT};
use kition_workspace::earlier_design;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::files::{Resolved, resolve_safe};
use super::package::{ReceivedHistory, bind_entry, receive_entry};
use crate::request::Request;

/// The most bytes of versions a copy takes with it, the newest first: they are in memory together.
const MAX_STATES: u64 = 256 << 20;

/// The file to open for a workspace file.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Renewed {
    /// The file itself, or its copy.
    pub path: String,
    /// Whether an earlier editor wrote the file: its own extension's editor may not open it.
    pub earlier: bool,
    /// Whether the copy, made now, came without versions the file has.
    pub versions_left: bool,
}

/// What opens for the workspace file `path`. With `make`, an earlier design is given its copy;
/// without, it is only looked at and nothing is written.
pub fn renew_document(root: &Path, request: &Request, access: Access) -> io::Result<Renewed> {
    let make = request.bool("make");
    let source = resolve_safe(root, &request.str("path"), false, !make)?;
    let itself = |earlier| Renewed {
        path: source.relative.clone(),
        earlier,
        versions_left: false,
    };
    if !make {
        return match earlier_design::is_earlier(&source.absolute) {
            Ok(earlier) => Ok(itself(earlier)),
            // Its editor says that it is gone.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(itself(false)),
            Err(error) => Err(error),
        };
    }
    let Some(copy) = earlier_design::to_mockup(&source.absolute, Some(root))? else {
        return Ok(itself(false));
    };
    let name = copy.path.file_name().unwrap_or_default().to_string_lossy();
    let path = match source.relative.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{name}"),
        None => name.into_owned(),
    };
    let versions_left = copy.made
        && !copy_versions(root, access, &source, &path).unwrap_or_else(|error| {
            tracing::warn!("{path} is made without the versions of its original: {error}");
            false
        });
    Ok(Renewed {
        path,
        earlier: true,
        versions_left,
    })
}

/// The copy of the earlier design `path` as bytes, for one that cannot be written beside it.
pub fn renewed_bytes(path: &Path, root: Option<&Path>) -> io::Result<Vec<u8>> {
    earlier_design::mockup_bytes(path, root)?
        .ok_or_else(|| super::safety::invalid("the file is no earlier design"))
}

/// Gives the copy at the workspace path `copy` the versions `source` has, each as today's editor
/// reads it. Answers whether all of them came: one that cannot be read, or that is past what fits in
/// memory, stays with the source alone.
fn copy_versions(root: &Path, access: Access, source: &Resolved, copy: &str) -> io::Result<bool> {
    let store = DocumentStore::new(root);
    let Some(file_id) = store.file_id(&source.relative)? else {
        return Ok(true);
    };
    let (mut kept, mut states, mut size) = (Vec::new(), BTreeMap::new(), 0);
    let mut all = true;
    for checkpoint in store.history(&file_id)? {
        size += checkpoint.size;
        let state = if size > MAX_STATES {
            None
        } else {
            store
                .read_checkpoint(&file_id, &checkpoint.id)
                .ok()
                .filter(|state| state.blobs.is_empty())
                .and_then(|state| {
                    earlier_design::mockup_state(&source.absolute, Some(root), &state.snapshot)
                })
        };
        let Some(state) = state else {
            all = false;
            continue;
        };
        let mut checkpoint = checkpoint;
        checkpoint.state = hex::encode(Sha256::digest(&state));
        checkpoint.size = state.len() as u64;
        checkpoint.blobs = None;
        states.insert(checkpoint.state.clone(), state);
        kept.push(checkpoint);
    }
    if kept.is_empty() {
        return Ok(all);
    }
    kept.reverse();
    let history = ReceivedHistory {
        history: serde_json::to_vec(&json!({ "format": HISTORY_FORMAT, "checkpoints": kept }))?,
        states,
    };
    let kit = earlier_design::kit();
    let entry = receive_entry(root, access, copy, kit, None, Some(&history))?;
    bind_entry(root, access, copy, &entry)?;
    Ok(all && store.history(&entry)?.len() == kept.len())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::fs;

    use kition_document_store::{CheckpointInput, Save, Write};
    use serde_json::Value;

    use super::*;

    const DESIGN: &[u8] =
        include_bytes!("../../../crates/kition-workspace/tests/fixtures/earlier/App.kdesign");

    fn request(path: &str, make: bool) -> Request {
        Request::new(Some(json!({ "path": path, "make": make })))
    }

    fn workspace() -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        fs::create_dir(root.join("Work")).unwrap();
        fs::write(root.join("Work/App.kdesign"), DESIGN).unwrap();
        (folder, root)
    }

    fn renewed(path: &str, earlier: bool, versions_left: bool) -> Renewed {
        Renewed {
            path: path.to_owned(),
            earlier,
            versions_left,
        }
    }

    #[test]
    fn an_earlier_design_is_only_looked_at_until_its_copy_is_asked_for() {
        let (_folder, root) = workspace();
        let look =
            |path: &str| renew_document(&root, &request(path, false), Access::ReadOnly).unwrap();
        assert_eq!(
            look("Work/App.kdesign"),
            renewed("Work/App.kdesign", true, false)
        );
        assert_eq!(fs::read_dir(root.join("Work")).unwrap().count(), 1);
        // One that is gone is its editor's to tell.
        assert_eq!(
            look("Work/None.kdesign"),
            renewed("Work/None.kdesign", false, false)
        );
        let make =
            || renew_document(&root, &request("Work/App.kdesign", true), Access::ReadOnly).unwrap();
        assert_eq!(make(), renewed("Work/App.kmockup", true, false));
        assert_eq!(make(), renewed("Work/App.kmockup", true, false));
        assert_eq!(fs::read(root.join("Work/App.kdesign")).unwrap(), DESIGN);
        assert_eq!(fs::read_dir(root.join("Work")).unwrap().count(), 2);
    }

    /// The versions the person can go back to come with the copy, and stay with the original.
    #[test]
    fn the_copy_of_an_earlier_design_has_its_versions() {
        let (_folder, root) = workspace();
        let store = DocumentStore::new(&root);
        let id = store.assign_file_id("Work/App.kdesign").unwrap();
        let meta = json!({ "fileId": id, "kit": "kit.design", "path": "Work/App.kdesign", "fileStamp": "" });
        let state = |name: &str| {
            format!(
                "{{\"kdm\":1,\"kit\":\"kit.design\",\"version\":\"{name}\",\"objects\":{{\n\"a\":{{\"$type\":\"Node\",\"name\":\"{name}\"}},\n\"design\":{{\"$type\":\"Design\"}}\n}}}}\n"
            )
        };
        let save = |snapshot: &str, version: &str| {
            store
                .write_entry(
                    Access::Writer,
                    &id,
                    Save {
                        write: Write {
                            meta: &meta,
                            snapshot: snapshot.as_bytes(),
                            version,
                            blobs: Some(&[]),
                            comments: None,
                        },
                        checkpoint: Some(CheckpointInput {
                            origin: "kit".to_owned(),
                            label: Some(version.to_owned()),
                            ..CheckpointInput::default()
                        }),
                        expected: None,
                    },
                )
                .unwrap();
        };
        save(&state("first"), "first");
        save(&state("second"), "second");
        let labels = |id: &str| -> Vec<Option<String>> {
            let history = store.history(id).unwrap();
            history
                .into_iter()
                .map(|checkpoint| checkpoint.label)
                .collect()
        };
        let both = ["second", "first"].map(|label| Some(label.to_owned()));
        assert_eq!(labels(&id), both);

        // Without the store the document opens all the same, and the person is told.
        let make = |access| renew_document(&root, &request("Work/App.kdesign", true), access);
        assert_eq!(
            make(Access::ReadOnly).unwrap(),
            renewed("Work/App.kmockup", true, true)
        );
        fs::remove_file(root.join("Work/App.kmockup")).unwrap();

        assert_eq!(
            make(Access::Writer).unwrap(),
            renewed("Work/App.kmockup", true, false)
        );
        let copy = store.file_id("Work/App.kmockup").unwrap().unwrap();
        assert_ne!(copy, id);
        assert_eq!(labels(&copy), both);
        assert_eq!(labels(&id), both);
        let first = store.history(&copy).unwrap().pop().unwrap();
        let first = store.read_checkpoint(&copy, &first.id).unwrap().snapshot;
        let first: Value = serde_json::from_slice(&first).unwrap();
        assert_eq!(
            first,
            json!({ "kdm": 1, "kit": "kit.mockup", "version": "first", "objects": {
                "a": { "$type": "Node", "name": "first" }, "mockup": { "$type": "Mockup" }
            } })
        );
    }
}
