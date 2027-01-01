//! What opens for a workspace file that an earlier editor wrote: its copy for the editor of today,
//! with the newest of its versions and its comments' people (`kition_workspace::earlier_design`). The
//! file itself, its data in the document store and its history stay as they are.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use kition_document_store::{Access, DocumentStore, Generation, HISTORY_FORMAT};
use kition_workspace::earlier_design::{self, Draft, Prepared};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::files::{Resolved, resolve_safe};
use super::package::{ReceivedHistory, bind_unchanged, receive_entry, write_received};
use crate::request::Request;

/// The most bytes of versions a copy takes with it: they are in memory together.
const MAX_STATES: u64 = 256 << 20;

/// The file to open for a workspace file.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Renewed {
    /// The file itself, or its copy.
    pub path: String,
    /// Whether an earlier editor wrote the file: its own extension's editor may not open it.
    pub earlier: bool,
    /// Whether the copy, made now, came without some of the versions the file has.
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
    let beside = |copy: &Path| {
        let name = copy.file_name().unwrap_or_default().to_string_lossy();
        match source.relative.rsplit_once('/') {
            Some((folder, _)) => format!("{folder}/{name}"),
            None => name.into_owned(),
        }
    };
    let (path, versions_left) = match earlier_design::prepare(&source.absolute, Some(root))? {
        None => return Ok(itself(false)),
        Some(Prepared::There(copy)) => (beside(&copy), false),
        Some(Prepared::New(draft)) => place_with_data(root, access, &source, *draft, beside)?,
    };
    Ok(Renewed {
        path,
        earlier: true,
        versions_left,
    })
}

/// Gives the copy its name, and what the document store has of `source`: made ready before anybody
/// sees the copy, and attached unless the copy got data of its own by then (someone opened it at once).
/// Answers its workspace path, and whether versions stayed with `source` alone. The copy opens
/// whatever becomes of them.
fn place_with_data(
    root: &Path,
    access: Access,
    source: &Resolved,
    draft: Draft,
    beside: impl Fn(&Path) -> String,
) -> io::Result<(String, bool)> {
    let store = DocumentStore::new(root);
    let carried = carry(&store, source, &draft, MAX_STATES).unwrap_or_else(|error| {
        tracing::warn!("the data of {} cannot be read: {error}", source.relative);
        Carried {
            is_whole: false,
            ..Carried::default()
        }
    });
    // The store takes the finished file's hash now: renamed before its first save, the copy is known by it.
    let entry = carried.store(root, access, &beside(draft.file()));
    let before = store.read_index().map(|index| index.entries);
    let placed = draft.place();
    let attached = match (&entry, &placed, before) {
        (Ok(Some(entry)), Ok(copy), Ok(before)) if copy.made => {
            let path = beside(&copy.path);
            let bound = bind_unchanged(root, access, &path, &entry.id, before.get(&path));
            if matches!(bound, Ok(true))
                && let Err(error) = carried.name(&store, access, &path, entry)
            {
                tracing::warn!("the data of {path} names it from its next save on: {error}");
            }
            bound
        }
        _ => Ok(false),
    };
    let is_attached = matches!(attached, Ok(true));
    for error in [entry.as_ref().err(), attached.as_ref().err()]
        .into_iter()
        .flatten()
    {
        tracing::warn!(
            "the copy of {} has none of its data: {error}",
            source.relative
        );
    }
    if let (Ok(Some(entry)), false) = (&entry, is_attached) {
        // Nothing names it.
        let _ = store.delete_entry(access, &entry.id, None);
    }
    let copy = placed?;
    let has_versions = match &entry {
        Ok(Some(entry)) => is_attached && entry.is_whole,
        _ => carried.history.is_none(),
    };
    Ok((
        beside(&copy.path),
        copy.made && !(carried.is_whole && has_versions),
    ))
}

/// The copy of the earlier design `path` as bytes, for one that cannot be written beside it.
pub fn renewed_bytes(path: &Path, root: Option<&Path>) -> io::Result<Vec<u8>> {
    earlier_design::mockup_bytes(path, root)?
        .ok_or_else(|| super::safety::invalid("the file is no earlier design"))
}

/// What a copy takes from the document store.
#[derive(Default)]
struct Carried {
    history: Option<ReceivedHistory>,
    /// How many versions are in `history`.
    count: usize,
    /// The comments part as it is: the comments are in the file, the part says who wrote them.
    comments: Option<Vec<u8>>,
    /// Whether these are all the versions there are.
    is_whole: bool,
}

/// The newest versions of `source` that hold no more than `most` bytes together, each as today's editor
/// reads it, and its comments part. A version with pictures of its own, or one that does not read, is
/// passed over.
fn carry(
    store: &DocumentStore,
    source: &Resolved,
    draft: &Draft,
    most: u64,
) -> io::Result<Carried> {
    let mut carried = Carried {
        is_whole: true,
        ..Carried::default()
    };
    let Some(file_id) = store.file_id(&source.relative)? else {
        return Ok(carried);
    };
    carried.comments = store.read_comments(&file_id)?;
    let (mut kept, mut states, mut size) = (Vec::new(), BTreeMap::new(), 0_u64);
    for mut checkpoint in store.history(&file_id)? {
        // Read with the version, the pictures could be any size.
        let has_blobs = checkpoint
            .blobs
            .as_ref()
            .is_some_and(|blobs| blobs.files().next().is_some());
        if has_blobs {
            carried.is_whole = false;
            continue;
        }
        if size.saturating_add(checkpoint.size) > most {
            carried.is_whole = false;
            break;
        }
        let Some(state) = store
            .read_checkpoint(&file_id, &checkpoint.id)
            .ok()
            .and_then(|state| draft.state(&state.snapshot))
        else {
            carried.is_whole = false;
            continue;
        };
        // What it says its size is, and what it is.
        size = size.saturating_add(checkpoint.size.max(state.len() as u64));
        if size > most {
            carried.is_whole = false;
            break;
        }
        checkpoint.state = hex::encode(Sha256::digest(&state));
        checkpoint.size = state.len() as u64;
        checkpoint.blobs = None;
        states.insert(checkpoint.state.clone(), state);
        kept.push(checkpoint);
    }
    kept.reverse();
    carried.count = kept.len();
    if !kept.is_empty() {
        let history = json!({ "format": HISTORY_FORMAT, "checkpoints": kept });
        carried.history = Some(ReceivedHistory {
            history: serde_json::to_vec(&history)?,
            states,
        });
    }
    Ok(carried)
}

/// An entry of the store with what a copy takes, which no file has yet.
struct Stored {
    id: String,
    generation: Generation,
    /// Whether the store took every version.
    is_whole: bool,
}

impl Carried {
    /// `None` when there is nothing to store.
    fn store(&self, root: &Path, access: Access, path: &str) -> io::Result<Option<Stored>> {
        if self.history.is_none() && self.comments.is_none() {
            return Ok(None);
        }
        let (kit, comments) = (earlier_design::kit(), self.comments.as_deref());
        let id = receive_entry(root, access, path, kit, comments, self.history.as_ref())?;
        let store = DocumentStore::new(root);
        let is_whole = store
            .history(&id)
            .is_ok_and(|versions| versions.len() == self.count);
        Ok(Some(Stored {
            generation: store.generation(&id)?,
            id,
            is_whole,
        }))
    }

    /// The copy with the data `entry` is at `path` now. Refused when somebody saved it by then: their
    /// save says so too.
    fn name(
        &self,
        store: &DocumentStore,
        access: Access,
        path: &str,
        entry: &Stored,
    ) -> io::Result<()> {
        let (kit, comments) = (earlier_design::kit(), self.comments.as_deref());
        let expected = Some(entry.generation);
        write_received(store, access, &entry.id, path, kit, comments, expected)
    }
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

    /// The comments part of a design: who wrote the comments that are in the file.
    const COMMENTS: &[u8] = br#"{"format":"kition-comments/1","role":"mirror","file":{"sha256":"2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae"},"threads":[]}"#;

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
                            comments: Some(COMMENTS),
                        },
                        checkpoint: Some(CheckpointInput {
                            origin: "kit".to_owned(),
                            label: Some(version.to_owned()),
                            ..CheckpointInput::default()
                        }),
                        expected: None,
                        file: None,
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
        assert_eq!(
            store.read_comments(&copy).unwrap().as_deref(),
            Some(COMMENTS)
        );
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

    /// The versions of `App.kdesign` in a new store, the oldest first.
    fn with_versions(root: &Path, versions: &[(&str, &[u8])]) -> (DocumentStore, String) {
        let store = DocumentStore::new(root);
        let id = store.assign_file_id("Work/App.kdesign").unwrap();
        let meta = json!({ "fileId": id, "kit": "kit.design", "path": "Work/App.kdesign", "fileStamp": "" });
        for (version, blobs) in versions {
            let snapshot = format!(
                "{{\"kdm\":1,\"kit\":\"kit.design\",\"objects\":{{\"a\":{{\"$type\":\"Node\",\"name\":\"{version}\"}}}}}}"
            );
            let write = Write {
                meta: &meta,
                snapshot: snapshot.as_bytes(),
                version,
                blobs: Some(blobs),
                comments: None,
            };
            let checkpoint = CheckpointInput {
                origin: "kit".to_owned(),
                label: Some((*version).to_owned()),
                ..CheckpointInput::default()
            };
            let save = Save {
                write,
                checkpoint: Some(checkpoint),
                expected: None,
                file: None,
            };
            store.write_entry(Access::Writer, &id, save).unwrap();
        }
        (store, id)
    }

    fn draft(root: &Path) -> (Resolved, Draft) {
        let source = resolve_safe(root, "Work/App.kdesign", false, false).unwrap();
        match earlier_design::prepare(&source.absolute, Some(root)).unwrap() {
            Some(Prepared::New(draft)) => (source, *draft),
            _ => panic!("the design has no copy yet"),
        }
    }

    fn labels(carried: &Carried) -> Vec<String> {
        let Some(history) = &carried.history else {
            return Vec::new();
        };
        let history: Value = serde_json::from_slice(&history.history).unwrap();
        let checkpoints = history["checkpoints"].as_array().unwrap();
        assert_eq!(checkpoints.len(), carried.count);
        let label = |checkpoint: &Value| checkpoint["label"].as_str().unwrap().to_owned();
        checkpoints.iter().map(label).collect()
    }

    /// The newest versions come, as many as fit; the older ones stay with the original.
    #[test]
    fn a_copy_takes_the_newest_versions_that_fit() {
        let (_folder, root) = workspace();
        let versions = [("first", &b""[..]), ("second", b""), ("third", b"")];
        let (store, id) = with_versions(&root, &versions);
        let size: u64 = store
            .history(&id)
            .unwrap()
            .iter()
            .map(|it| it.size)
            .min()
            .unwrap();
        let (source, draft) = draft(&root);
        for (most, whole, expected) in [
            (4 * size, true, &["first", "second", "third"][..]),
            (3 * size - 10, false, &["second", "third"]),
            (size, false, &["third"]),
            (size - 1, false, &[]),
        ] {
            let carried = carry(&store, &source, &draft, most).unwrap();
            assert_eq!(labels(&carried), expected, "{most}");
            assert_eq!(carried.is_whole, whole, "{most}");
        }
        assert_eq!(store.history(&id).unwrap().len(), 3);
    }

    /// A version with pictures of its own stays with the original, and the others come.
    #[test]
    fn a_version_with_pictures_of_its_own_stays_with_the_original() {
        let (_folder, root) = workspace();
        let picture = b"picture";
        let mut bundle = hex::encode(Sha256::digest(picture)).into_bytes();
        bundle.extend((picture.len() as u64).to_le_bytes());
        bundle.extend(picture);
        let versions = [("first", &b""[..]), ("pictures", &bundle), ("last", b"")];
        with_versions(&root, &versions);
        let made = renew_document(&root, &request("Work/App.kdesign", true), Access::Writer);
        assert_eq!(made.unwrap(), renewed("Work/App.kmockup", true, true));
        let store = DocumentStore::new(&root);
        let copy = store.file_id("Work/App.kmockup").unwrap().unwrap();
        let labels: Vec<_> = store.history(&copy).unwrap();
        let labels: Vec<_> = labels.into_iter().filter_map(|it| it.label).collect();
        assert_eq!(labels, ["last", "first"]);
    }

    /// The copy is known by its content from the start: renamed outside Kition before its first save, it
    /// has its versions still, also when its name was another file's.
    #[test]
    fn a_copy_renamed_before_its_first_save_keeps_its_versions() {
        for taken in [false, true] {
            let (_folder, root) = workspace();
            with_versions(&root, &[("first", b""), ("second", b"")]);
            let there = |name: &str| root.join("Work").join(name);
            if taken {
                fs::write(there("App.kmockup"), b"another").unwrap();
            }
            let name = if taken {
                "App 2.kmockup"
            } else {
                "App.kmockup"
            };
            let made = renew_document(&root, &request("Work/App.kdesign", true), Access::Writer);
            let path = format!("Work/{name}");
            assert_eq!(made.unwrap(), renewed(&path, true, false));
            let store = DocumentStore::new(&root);
            let copy = store.file_id(&path).unwrap().unwrap();
            let entry = store.read_entry(&copy).unwrap().unwrap();
            assert_eq!(entry.meta["path"], path);

            fs::rename(there(name), there("Final.kmockup")).unwrap();
            let known = store.recognize("Work/Final.kmockup").unwrap();
            assert_eq!(known.as_ref(), Some(&copy), "{name}");
            assert_eq!(store.history(&copy).unwrap().len(), 2);
        }
    }

    /// Whoever opens the copy the moment it is there may have saved versions of it: they are not
    /// replaced by the original's.
    #[test]
    fn a_copy_that_got_data_of_its_own_keeps_it() {
        let (_folder, root) = workspace();
        let store = DocumentStore::new(&root);
        fs::write(root.join("Work/App.kmockup"), b"x").unwrap();
        let theirs = store.assign_file_id("Work/App.kmockup").unwrap();
        let ours = "0b8f6f0e-6f0a-4c6e-9d5e-0a4d6c3f1a11";
        let bind = |before: Option<&String>| {
            bind_unchanged(&root, Access::Writer, "Work/App.kmockup", ours, before).unwrap()
        };
        assert!(!bind(None));
        assert_eq!(
            store.file_id("Work/App.kmockup").unwrap(),
            Some(theirs.clone())
        );
        // The binding a file that is gone had says nothing of the copy.
        assert!(bind(Some(&theirs)));
        assert_eq!(
            store.file_id("Work/App.kmockup").unwrap().as_deref(),
            Some(ours)
        );
    }
}
