// Copied from kition-sdk crates/kition-kits/tests/document_data.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! What a headless document reads of its file's document data and keeps, through real opens and
//! saves of the mock kit (document-data standard section 5): the record of what a document read
//! belongs to its session, so a document reused with unsaved comments is not reconciled over, a
//! clean one whose stored data moved on is brought in line before it writes, a document the kit
//! replaced (its process restarted) reads the data again before it writes, a failure to read is
//! held only for the session it happened in, and stopping the kit keeps the comments a save of it
//! keeps.
//!
//! The mock keeps comment threads in its KDM state (`KITION_KIT_MOCK_THREADS=1`), and the kit's
//! `.example` files have no place for comments (`collaboration.comments.home`), so the comments
//! part beside the file is their home. The kits stand in for the mock through shell-script
//! launchers, so these tests run on Unix.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use kition_kits::{Caller, ExpectedVersion, FileWrite, KitDefinition, KitManager};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

#[path = "support/binary.rs"]
mod binary;

const FILE: &str = "Plan.example";

fn kit() -> &'static KitDefinition {
    let mut manifest: Value = serde_json::from_str(include_str!("support/example.json")).unwrap();
    manifest["collaboration"] = json!({ "comments": { "home": [".example"] } });
    // The mock makes new files of its own format.
    manifest["creates"][0]["id"] = json!("mock.text");
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

struct Fixture {
    kits: KitManager,
    workspace: tempfile::TempDir,
    _bin: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self::with_threads("1")
    }

    /// The mock with `KITION_KIT_MOCK_THREADS=<threads>` (`0`: it keeps no comments).
    fn with_threads(threads: &str) -> Self {
        Self::with_env(&format!("KITION_KIT_MOCK_THREADS={threads}"))
    }

    /// The mock with `env` (`NAME=value …`) set for it.
    fn with_env(env: &str) -> Self {
        let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
        let bin = tempfile::tempdir().unwrap();
        let executable = bin.path().join("kition-example");
        std::fs::write(
            &executable,
            format!(
                "#!/bin/sh\nKITION_KIT_MOCK_AS=kit.example:example KITION_KIT_MOCK_VERSION=0.1.0 KITION_KIT_MOCK_KDM_STATE=full {env} exec '{}' \"$@\"\n",
                mock.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(workspace.path().join(FILE), "plan").unwrap();
        let root = std::fs::canonicalize(workspace.path()).unwrap();
        let kits = KitManager::new(Some(root), vec![(kit(), Some(executable))]);
        Self { kits, workspace, _bin: bin }
    }

    fn root(&self) -> PathBuf {
        std::fs::canonicalize(self.workspace.path()).unwrap()
    }

    fn store(&self) -> kition_document_store::DocumentStore {
        kition_document_store::DocumentStore::new(self.root())
    }

    /// The manifest of the file's draft.
    fn draft_manifest(&self) -> PathBuf {
        let store = self.store();
        let file_id = store.file_id(FILE).unwrap().unwrap();
        store.drafts_dir(&file_id).unwrap().join("draft.json")
    }

    /// Commits `bodies` as the comments part of the file, as an editor does.
    fn commit(&self, bodies: &[&str]) -> kition_document_store::Generation {
        self.commit_at(FILE, bodies)
    }

    /// Commits `bodies` as the comments part of the workspace file `path`.
    fn commit_at(&self, path: &str, bodies: &[&str]) -> kition_document_store::Generation {
        let store = self.store();
        let file_id = store.assign_file_id(path).unwrap();
        let meta = json!({ "fileId": file_id, "kit": "kit.example", "path": path, "fileStamp": "s" });
        let lock = kition_document_store::StoreLock::open(&self.root());
        let access = kition_document_store::Access::of(&lock);
        let part = part(&self.root(), bodies);
        let written = match store.read_entry(&file_id).unwrap() {
            Some(entry) => {
                let write = kition_document_store::Write {
                    meta: &entry.meta,
                    snapshot: &entry.snapshot,
                    version: &entry.version,
                    blobs: entry.blobs.as_deref(),
                    comments: Some(&part),
                };
                store
                    .write_entry(access, &file_id, kition_document_store::Save { write, checkpoint: None, expected: None, file: None })
                    .unwrap()
                    .written
                    .generation
            }
            None => store.write_comments(access, &file_id, &meta, &part, None).unwrap(),
        };
        lock.release();
        written
    }

    /// The comment bodies stored beside the file, sorted.
    fn stored(&self) -> Vec<String> {
        self.stored_at(FILE)
    }

    /// The comment bodies stored beside the workspace file `path`, sorted.
    fn stored_at(&self, path: &str) -> Vec<String> {
        let store = self.store();
        let Some(file_id) = store.file_id(path).unwrap() else { return Vec::new() };
        let Some(bytes) = store.read_data(&file_id).unwrap().comments().map(<[u8]>::to_vec) else { return Vec::new() };
        bodies(&serde_json::from_slice(&bytes).unwrap())
    }

    async fn open(&self) -> String {
        self.kits.open(Caller::Agent, FILE).await.unwrap_or_else(|error| panic!("{error}")).document_id
    }

    async fn comment(&self, document_id: &str, body: &str) {
        let params = Map::from_iter([("body".to_owned(), json!(body))]);
        self.kits.execute(Caller::Agent, "kit.example", document_id, "comment.add", params).await.unwrap_or_else(|error| panic!("{error}"));
    }

    async fn append(&self, document_id: &str, text: &str) {
        let params = Map::from_iter([("text".to_owned(), json!(text))]);
        self.kits.execute(Caller::Agent, "kit.example", document_id, "text.append", params).await.unwrap_or_else(|error| panic!("{error}"));
    }

    /// The comment bodies the open document holds, sorted.
    async fn held(&self, document_id: &str) -> Vec<String> {
        let answer = self.kits.execute(Caller::User, "kit.example", document_id, "comment.list", Map::new()).await.unwrap();
        bodies(&answer.result.unwrap_or(Value::Null))
    }

    async fn save(&self, document_id: &str) -> Vec<String> {
        self.kits.save(Caller::Agent, "kit.example", document_id).await.unwrap_or_else(|error| panic!("{error}")).warnings
    }
}

fn sha256(path: &Path) -> String {
    hex::encode(Sha256::digest(std::fs::read(path).unwrap()))
}

fn part(root: &Path, bodies: &[&str]) -> Vec<u8> {
    let threads: Vec<Value> = bodies
        .iter()
        .enumerate()
        .map(|(n, body)| {
            json!({ "id": format!("thread:s{n}"), "anchor": { "page": "p1" }, "resolved": false,
                "comments": [{ "id": format!("comment:s{n}"), "author": "u_person", "body": body }] })
        })
        .collect();
    json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": sha256(&root.join(FILE)) }, "threads": threads })
        .to_string()
        .into_bytes()
}

fn bodies(list: &Value) -> Vec<String> {
    let mut bodies: Vec<String> = list["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|thread| thread["comments"].as_array().cloned().unwrap_or_default())
        .filter_map(|comment| comment["body"].as_str().map(str::to_owned))
        .collect();
    bodies.sort();
    bodies
}

/// An open of a document already open with an unsaved comment answers that document, and its
/// record stays as it is: the stored part is not reconciled over it again, so the comment is not
/// taken away, and the save keeps it with the stored one.
#[tokio::test]
async fn an_open_that_reuses_a_document_with_unsaved_comments_does_not_reconcile_over_them() {
    let f = Fixture::new();
    f.commit(&["Stored"]);
    let id = f.open().await;
    assert_eq!(f.held(&id).await, ["Stored"]);
    f.comment(&id, "Unsaved").await;
    let again = f.open().await;
    assert_eq!(again, id, "the document already open");
    assert_eq!(f.held(&id).await, ["Stored", "Unsaved"], "nothing reconciled over the unsaved comment");
    assert!(f.save(&id).await.is_empty());
    assert_eq!(f.stored(), ["Stored", "Unsaved"]);
    f.kits.shutdown().await;
}

/// A clean document reused while its stored data moved on is brought in line with it before it
/// writes: another editor deleted the last thread (its commit has no comments part), so the next
/// save of the reused document does not bring the deleted thread back.
#[tokio::test]
async fn a_clean_reused_document_follows_stored_data_that_moved_on() {
    let f = Fixture::new();
    f.commit(&["Stored"]);
    let id = f.open().await;
    assert_eq!(f.held(&id).await, ["Stored"]);
    // Another editor commits a state with no comments part (the last thread deleted).
    let store = f.store();
    let file_id = store.file_id(FILE).unwrap().unwrap();
    let meta = json!({ "fileId": file_id, "kit": "kit.example", "path": FILE, "fileStamp": "s" });
    let write = kition_document_store::Write { meta: &meta, snapshot: b"editor", version: "AQ==", blobs: None, comments: None };
    store
        .write_entry(
            kition_document_store::Access::Writer,
            &file_id,
            kition_document_store::Save { write, checkpoint: None, expected: None, file: None },
        )
        .unwrap();
    assert_eq!(f.open().await, id);
    assert_eq!(f.held(&id).await, Vec::<String>::new(), "the deleted thread is gone from the reused document");
    f.append(&id, " more").await;
    assert!(f.save(&id).await.is_empty());
    assert_eq!(f.stored(), Vec::<String>::new(), "the save does not bring the deleted thread back");
    f.kits.shutdown().await;
}

/// The kit's process ends (here the manager stops it) and the document is reached again through
/// its public id: the new process's document reads the stored data again before it writes, so its
/// save keeps the stored comments instead of an empty list.
#[tokio::test]
async fn a_document_whose_process_was_replaced_reads_the_data_again_before_it_writes() {
    let f = Fixture::new();
    f.commit(&["Stored"]);
    let id = f.open().await;
    f.kits.shutdown().await;
    f.append(&id, " more").await;
    assert_eq!(f.held(&id).await, ["Stored"], "the replacement document brought the comments in");
    assert!(f.save(&id).await.is_empty());
    assert_eq!(f.stored(), ["Stored"]);
    f.kits.shutdown().await;
}

/// Data that did not read holds the document's writes for that session only: once it reads again,
/// the document closed and opened afresh writes again.
#[tokio::test]
async fn a_failure_to_read_holds_writes_for_its_session_only() {
    let f = Fixture::new();
    f.commit(&["Stored"]);
    let store = f.store();
    let file_id = store.file_id(FILE).unwrap().unwrap();
    let manifest = f.root().join(".kition/data").join(&file_id).join("meta.json");
    let good = std::fs::read(&manifest).unwrap();
    std::fs::write(&manifest, b"{ torn").unwrap();
    let id = f.open().await;
    f.append(&id, " more").await;
    let warnings = f.save(&id).await;
    assert!(warnings.iter().any(|warning| warning.contains("left as they are")), "{warnings:?}");
    assert_eq!(std::fs::read(&manifest).unwrap(), b"{ torn", "nothing written over it");
    // Repaired, then closed and opened again: this session read it, so its save keeps them.
    std::fs::write(&manifest, &good).unwrap();
    f.kits.close("kit.example", &id, false).await.unwrap();
    let id = f.open().await;
    f.comment(&id, "Added").await;
    let warnings = f.save(&id).await;
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(f.stored(), ["Added", "Stored"]);
    f.kits.shutdown().await;
}

/// Stopping the kits saves a document with unsaved edits as a save does: its comments, which its
/// file cannot hold, are kept beside it too.
#[tokio::test]
async fn stopping_the_kits_keeps_the_comments_of_the_documents_it_saves() {
    let f = Fixture::new();
    let id = f.open().await;
    f.comment(&id, "Before stopping").await;
    f.kits.shutdown().await;
    assert_eq!(f.stored(), ["Before stopping"]);
}

/// A draft that cannot be stored when the kits stop does not keep the file's own document, open in
/// the same process, from being saved.
#[tokio::test]
async fn stopping_the_kits_saves_the_document_beside_a_draft_that_cannot_be_stored() {
    let f = Fixture::new();
    let drafts = f.kdm_state_draft().await;
    let id = f.open().await;
    f.append(&id, " unsaved").await;
    std::fs::set_permissions(&drafts, std::fs::Permissions::from_mode(0o500)).unwrap();
    f.kits.shutdown().await;
    std::fs::set_permissions(&drafts, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(std::fs::read_to_string(f.root().join(FILE)).unwrap(), "plan unsaved");
}

/// A draft another process merged or discarded has nothing left to store: stopping the kits saves
/// the file's own document and makes no draft again.
#[tokio::test]
async fn stopping_the_kits_saves_the_document_beside_a_draft_that_is_gone() {
    let f = Fixture::new();
    let drafts = f.kdm_state_draft().await;
    let id = f.open().await;
    f.append(&id, " unsaved").await;
    std::fs::remove_dir_all(&drafts).unwrap();
    f.kits.shutdown().await;
    assert_eq!(std::fs::read_to_string(f.root().join(FILE)).unwrap(), "plan unsaved");
    assert!(!drafts.join("draft.json").exists());
}

impl Fixture {
    /// The agent's draft of the file, a fork of its KDM state with one edit, open in the kit.
    /// Answers the drafts folder.
    async fn kdm_state_draft(&self) -> PathBuf {
        let step = json!({ "command": "text.append", "params": { "text": " drafted" } });
        let kits = self.kits.clone().with_headless_drafts();
        let ran = kition_kits::tools::call(&kits, "example_run", &json!({ "path": FILE, "draft": true, "steps": [step] })).await;
        let ran = ran.unwrap_or_else(|| panic!("no tool")).unwrap_or_else(|error| panic!("{}", error.structured()));
        assert_eq!(ran.output["draft"]["state"], "open", "{}", ran.output);
        assert!(ran.output["draft"]["version"].is_string(), "{}", ran.output);
        let store = self.store();
        let dir = store.drafts_dir(&store.file_id(FILE).unwrap().unwrap()).unwrap();
        assert!(dir.join("draft.kdm").is_file(), "a fork of the KDM state");
        dir
    }

    /// A draft of the file kept as a copy of it (`file` mode), made by hand: `base` the file when it
    /// forked, `draft` the copy. Answers the drafts folder.
    fn file_draft(&self, base: &str, draft: &str) -> PathBuf {
        let store = self.store();
        let file_id = store.assign_file_id(FILE).unwrap();
        let dir = store.drafts_dir(&file_id).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("base.example"), base).unwrap();
        std::fs::write(dir.join("draft.example"), draft).unwrap();
        let meta = json!({
            "version": 1, "path": FILE, "kit": "kit.example", "mode": "file", "dataRead": "unknown", "listsComments": true,
            "state": "ready", "baseSha256": hex::encode(Sha256::digest(base.as_bytes())), "created": 1, "updated": 1
        });
        std::fs::write(dir.join("draft.json"), meta.to_string()).unwrap();
        dir
    }
}

/// A merge refuses while the file's headless document holds unsaved edits here (closing it would
/// drop them); saved, the merge goes on.
#[tokio::test]
async fn a_merge_refuses_while_the_document_holds_unsaved_edits() {
    let f = Fixture::new();
    f.file_draft("plan", "plan, drafted");
    let id = f.open().await;
    f.append(&id, " unsaved").await;
    let refused = kition_kits::drafts::merge(&f.kits, FILE, false, None).await.expect_err("merged over unsaved edits");
    assert_eq!(refused.code, "unsaved", "{}", refused.message);
    assert_eq!(std::fs::read_to_string(f.root().join(FILE)).unwrap(), "plan");
    assert!(f.save(&id).await.is_empty());
    // The file changed under the draft now: merging with overwrite replaces it.
    let merged = kition_kits::drafts::merge(&f.kits, FILE, true, None).await.unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!(merged["merged"], true, "{merged}");
    assert_eq!(std::fs::read_to_string(f.root().join(FILE)).unwrap(), "plan, drafted");
    f.kits.shutdown().await;
}

/// regressions/issue-draft-changed-as-it-merges: that is said at once, also while an edit of the draft is
/// under way, which a merge waits for.
#[tokio::test]
async fn a_merge_over_unsaved_edits_is_refused_without_a_wait_for_the_draft() {
    let f = Fixture::new();
    f.file_draft("plan", "plan, drafted");
    let id = f.open().await;
    f.append(&id, " unsaved").await;
    let store = f.store();
    let editing = store.lock_drafts(&store.file_id(FILE).unwrap().unwrap()).unwrap();
    let refused = kition_kits::drafts::merge(&f.kits, FILE, false, None).await.expect_err("merged over unsaved edits");
    drop(editing);
    assert_eq!(refused.code, "unsaved", "{}", refused.message);
    f.kits.shutdown().await;
}

/// A draft kept as a copy of a file whose format holds no comments: comments the agent added to the
/// copy cannot be kept by merging its bytes, so the draft, which holds their only copy, stays.
#[tokio::test]
async fn a_copy_draft_with_comments_its_format_cannot_hold_is_kept() {
    let f = Fixture::new();
    let dir = f.file_draft("plan", "plan, drafted");
    // The agent comments in its draft (the copy).
    let kits = f.kits.clone().with_headless_drafts();
    let step = json!({ "command": "comment.add", "params": { "body": "Only in the copy" } });
    let ran = kition_kits::tools::call(&kits, "example_run", &json!({ "path": FILE, "draft": true, "steps": [step] })).await;
    let ran = ran.unwrap_or_else(|| panic!("no tool")).unwrap_or_else(|error| panic!("{}", error.structured()));
    assert_eq!(ran.output["draft"]["state"], "open", "{}", ran.output);
    assert!(ran.output["draft"]["version"].is_string(), "{}", ran.output);
    let merged = kition_kits::drafts::merge(&f.kits, FILE, false, None).await.unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!(merged["draftKept"], true, "{merged}");
    assert!(dir.join("draft.json").is_file(), "the draft stays");
    f.kits.shutdown().await;
}

/// A draft whose folder cannot be removed is not reported discarded, and a merge that could not
/// remove it says the draft was kept.
#[tokio::test]
async fn a_removal_that_failed_is_reported() {
    let f = Fixture::new();
    let dir = f.file_draft("plan", "plan, drafted");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let discarded = kition_kits::drafts::discard(&f.kits, FILE).await.unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!(discarded["discarded"], false, "{discarded}");
    let merged = kition_kits::drafts::merge(&f.kits, FILE, false, None).await.unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!((merged["merged"].clone(), merged["draftKept"].clone()), (json!(true), json!(true)), "{merged}");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(dir.join("draft.json").is_file());
    f.kits.shutdown().await;
}

/// A file renamed after its draft forked: the list names the draft by the path the file is bound
/// to now, which merge and discard find.
#[tokio::test]
async fn a_listed_draft_follows_its_file_renamed() {
    let f = Fixture::new();
    f.file_draft("plan", "plan, drafted");
    let store = f.store();
    let mut index = store.read_index().unwrap();
    let file_id = index.entries.remove(FILE).unwrap();
    index.entries.insert("Renamed.example".to_owned(), file_id);
    store.write_index(&index.entries, index.version.as_deref()).unwrap();
    std::fs::rename(f.root().join(FILE), f.root().join("Renamed.example")).unwrap();
    let listed = kition_kits::drafts::list(&f.root());
    assert_eq!(listed[0]["path"], "Renamed.example", "{listed:?}");
    let discarded = kition_kits::drafts::discard(&f.kits, "Renamed.example").await.unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!(discarded["discarded"], true, "{discarded}");
    f.kits.shutdown().await;
}

/// regressions/issue-draft-list-links: a link, or a path in a draft's manifest, that leads out of the
/// workspace gives the list nothing of what is there, not even its hash.
#[tokio::test]
async fn the_list_of_drafts_reads_nothing_outside_the_workspace() {
    let f = Fixture::new();
    let folder = f.file_draft("plan", "plan, drafted");
    let manifest = folder.join("draft.json");
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.example");
    std::fs::write(&secret, "secret").unwrap();
    let hash = hex::encode(Sha256::digest(b"secret"));
    let list = || kition_kits::drafts::list(&f.root());
    let refused = |listed: &[Value], why: &str| {
        assert_eq!((listed[0]["versions"]["file"].clone(), listed[0]["stale"].clone()), (Value::Null, json!(true)), "{why}: {listed:?}");
        assert!(!json!(listed).to_string().contains(&hash), "{why}: {listed:?}");
    };

    // The file is a link to one outside.
    std::fs::remove_file(f.root().join(FILE)).unwrap();
    std::os::unix::fs::symlink(&secret, f.root().join(FILE)).unwrap();
    refused(&list(), "a link in place of the file");

    // The manifest names a file outside, and no entry of the index names another.
    let kept = std::fs::read(&manifest).unwrap();
    let store = f.store();
    let mut index = store.read_index().unwrap();
    index.entries.remove(FILE).unwrap();
    store.write_index(&index.entries, index.version.as_deref()).unwrap();
    let mut meta: Value = serde_json::from_slice(&kept).unwrap();
    for path in [secret.to_str().unwrap().to_owned(), format!("../{}/secret.example", outside.path().file_name().unwrap().to_string_lossy())] {
        meta["path"] = json!(path);
        std::fs::write(&manifest, meta.to_string()).unwrap();
        refused(&list(), &path);
    }

    // The manifest itself, or the folder it is in, is a link: there is no such draft.
    let elsewhere = outside.path().join("draft.json");
    std::fs::write(&elsewhere, &kept).unwrap();
    std::fs::remove_file(&manifest).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &manifest).unwrap();
    assert_eq!(list(), Vec::<Value>::new());
    std::fs::remove_file(&manifest).unwrap();
    std::fs::write(&manifest, &kept).unwrap();
    assert_eq!(list().len(), 1);
    std::fs::rename(&folder, outside.path().join("drafts")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("drafts"), &folder).unwrap();
    assert_eq!(list(), Vec::<Value>::new());
    f.kits.shutdown().await;
}

/// regressions/issue-draft-list-links: a pipe in the place of a file the list reads holds nobody up. A read
/// of one waits until something writes to it, which nothing does.
#[tokio::test]
async fn the_list_of_drafts_waits_for_no_pipe() {
    let f = Fixture::new();
    let folder = f.file_draft("plan", "plan, drafted");
    let list = |what: &str| {
        let (listed, wait) = std::sync::mpsc::channel();
        let root = f.root();
        std::thread::spawn(move || listed.send(kition_kits::drafts::list(&root)));
        wait.recv_timeout(std::time::Duration::from_secs(20)).unwrap_or_else(|_| panic!("the list waits for something to write to {what}"))
    };
    let pipe = |at: &Path| {
        std::fs::remove_file(at).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(at).status().unwrap().success());
    };
    pipe(&f.root().join(FILE));
    let listed = list("the document's file");
    assert_eq!((listed.len(), &listed[0]["versions"]["file"]), (1, &Value::Null), "{listed:?}");
    pipe(&folder.join("draft.example"));
    list("the draft's copy");
    pipe(&folder.join("draft.json"));
    assert_eq!(list("the draft's manifest"), Vec::<Value>::new());
    f.kits.shutdown().await;
}

/// A clean document whose comments a save could not keep (another app held the store) and whose
/// file then changed on disk keeps them across the reread: the kits keep them with the stored ones
/// once the store is free, and never write an empty list over the stored comments.
#[tokio::test]
async fn comments_a_save_did_not_keep_survive_a_change_on_disk() {
    let f = Fixture::new();
    f.commit(&["Stored"]);
    let id = f.open().await;
    f.comment(&id, "Added").await;
    let holder = kition_document_store::StoreLock::open(&f.root());
    assert!(holder.is_writer());
    let warnings = f.save(&id).await;
    assert!(warnings.iter().any(|warning| warning.contains("another app")), "{warnings:?}");
    std::fs::write(f.root().join(FILE), "plan, changed elsewhere").unwrap();
    f.kits.changed_on_disk(FILE).await;
    holder.release();
    assert_eq!(f.held(&id).await, ["Added", "Stored"], "the comments not kept stay in the document read again");
    f.kits.shutdown().await;
    assert_eq!(f.stored(), ["Added", "Stored"]);
}

/// The same document read again because an agent's call, an open or a reload found its file changed:
/// the comments nothing has stored stay in it, and are stored once they can be.
#[tokio::test]
async fn comments_a_save_did_not_keep_survive_every_way_a_file_is_read_again() {
    comments_survive_a_file_of("plan, changed elsewhere", false).await;
}

/// So they do when the other program's file is as long as the one the kit has, with its time.
#[tokio::test]
async fn comments_a_save_did_not_keep_survive_a_file_replaced_unseen() {
    comments_survive_a_file_of("PLAN", true).await;
}

/// Another program puts `theirs` in the file of a document with comments a save did not keep, with the
/// file's old time when `unseen`, and the kit reads it again, each way there is.
async fn comments_survive_a_file_of(theirs: &str, unseen: bool) {
    for way in ["call", "open", "reload"] {
        let f = Fixture::new();
        f.commit(&["Stored"]);
        let inspect = json!({ "path": FILE });
        let answer = kition_kits::tools::call(&f.kits, "example_inspect", &inspect).await.expect("a kit tool");
        answer.unwrap_or_else(|error| panic!("{way}: {}", error.structured()));
        let id = f.open().await;
        f.comment(&id, "Added").await;
        let holder = kition_document_store::StoreLock::open(&f.root());
        assert!(holder.is_writer());
        assert!(f.save(&id).await.iter().any(|warning| warning.contains("another app")), "{way}");
        let file = f.root().join(FILE);
        let time = std::fs::metadata(&file).unwrap().modified().unwrap();
        // Past the tick of the file system's clock.
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        std::fs::write(&file, theirs).unwrap();
        if unseen {
            std::fs::File::options().write(true).open(&file).unwrap().set_modified(time).unwrap();
        }
        match way {
            "call" => {
                let answer = kition_kits::tools::call(&f.kits, "example_inspect", &inspect).await.expect("a kit tool");
                answer.unwrap_or_else(|error| panic!("{}", error.structured()));
            }
            "open" => {
                f.open().await;
            }
            _ => {
                f.kits.reload("kit.example", &id).await.unwrap_or_else(|error| panic!("{error}"));
            }
        }
        holder.release();
        let id = f.open().await;
        assert_eq!(f.held(&id).await, ["Added", "Stored"], "{way}: the comments not kept stay in the document read again");
        f.append(&id, "!").await;
        assert!(f.save(&id).await.is_empty(), "{way}");
        assert_eq!(f.stored(), ["Added", "Stored"], "{way}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{theirs}!"), "{way}: the file as it is now");
        f.kits.shutdown().await;
    }
}

/// A document with the comment `Added`, which no save kept, whose file another program changed since,
/// and whose kit takes no comments back while the file `refuse` is there.
async fn with_comments_refused(refuse: &Path) -> (Fixture, kition_document_store::StoreLock) {
    std::fs::write(refuse, "").unwrap();
    let f = Fixture::with_threads(&format!("refuse:{}", refuse.display()));
    let id = f.open().await;
    f.comment(&id, "Added").await;
    let holder = kition_document_store::StoreLock::open(&f.root());
    assert!(holder.is_writer());
    assert!(f.save(&id).await.iter().any(|warning| warning.contains("another app")));
    std::fs::write(f.root().join(FILE), "plan, changed elsewhere").unwrap();
    let error = f.kits.open(Caller::Agent, FILE).await.expect_err("the comments are in no document").to_string();
    assert!(error.contains("open or save `Plan.example` again"), "{error}");
    (f, holder)
}

/// The kit reads the file again and does not take the comments back: they are in no document and in no
/// store. The open says so, and they stay with the host until one of the two takes them.
#[tokio::test]
async fn comments_a_kit_does_not_take_back_are_kept_until_it_does() {
    let signals = tempfile::tempdir().unwrap();
    let refuse = signals.path().join("refuse");
    let (f, holder) = with_comments_refused(&refuse).await;
    std::fs::remove_file(&refuse).unwrap();
    let id = f.open().await;
    assert_eq!(f.held(&id).await, ["Added"]);
    holder.release();
    assert!(f.save(&id).await.is_empty());
    assert_eq!(f.stored(), ["Added"]);
    f.kits.shutdown().await;
}

#[tokio::test]
async fn comments_a_kit_does_not_take_back_are_stored_beside_the_file() {
    let signals = tempfile::tempdir().unwrap();
    let refuse = signals.path().join("refuse");
    let (f, holder) = with_comments_refused(&refuse).await;
    holder.release();
    f.open().await;
    assert_eq!(f.stored(), ["Added"], "the kit does not take them still");
    std::fs::remove_file(&refuse).unwrap();
    f.kits.shutdown().await;
    assert_eq!(f.stored(), ["Added"]);
}

/// A host that stops stores what is held so, or says that it is lost.
#[tokio::test]
async fn comments_a_kit_does_not_take_back_are_stored_or_told_when_the_host_stops() {
    for stores in [true, false] {
        let signals = tempfile::tempdir().unwrap();
        let (f, holder) = with_comments_refused(&signals.path().join("refuse")).await;
        if stores {
            holder.release();
        }
        let lost = f.kits.shutdown().await;
        assert_eq!((lost.is_empty(), f.stored() == ["Added"]), (stores, stores), "{lost:?}");
        assert!(stores || (lost.len() == 1 && lost[0].contains("comments") && lost[0].contains(FILE)), "{lost:?}");
    }
}

/// A host stops with edits and a comment in a document whose file another program changed: the edits go to
/// a new file beside it. The comment goes with them, or the host says that it is lost.
#[tokio::test]
async fn the_comments_of_work_a_host_saves_beside_a_file_are_kept_or_told() {
    for stores in [true, false] {
        let f = Fixture::new();
        let id = f.open().await;
        f.comment(&id, "Added").await;
        f.append(&id, ", mine").await;
        std::fs::write(f.root().join(FILE), "plan, changed elsewhere").unwrap();
        let holder = kition_document_store::StoreLock::open(&f.root());
        if stores {
            holder.release();
        }
        let lost = f.kits.shutdown().await;
        let copy = "Plan (unsaved changes).example";
        assert_eq!(std::fs::read_to_string(f.root().join(copy)).unwrap(), "plan, mine");
        assert_eq!((lost.is_empty(), f.stored_at(copy) == ["Added"]), (stores, stores), "{lost:?}");
        assert!(stores || (lost.len() == 1 && lost[0].contains("the comments of `Plan.example`") && lost[0].contains(copy)), "{lost:?}");
    }
}

/// The comments a save did not keep are all the kit's process holds, and a call is cancelled while its
/// first question to the kit is out: the process goes on, as it does for edits no file holds.
#[tokio::test]
async fn a_cancelled_call_leaves_the_comments_a_save_did_not_keep() {
    let signals = tempfile::tempdir().unwrap();
    let told = signals.path().join("wait");
    let f = Fixture::with_env(&format!("KITION_KIT_MOCK_THREADS=1 KITION_KIT_MOCK_WAITS='{}'", told.display()));
    let id = f.open().await;
    f.comment(&id, "Added").await;
    let holder = kition_document_store::StoreLock::open(&f.root());
    assert!(f.save(&id).await.iter().any(|warning| warning.contains("another app")));

    std::fs::write(&told, "file.list").unwrap();
    let session = kition_kits::mcp::Session::single_message();
    let options = kition_kits::tools::CallOptions::default();
    let params = json!({ "name": "example_inspect", "arguments": { "path": FILE } });
    let message = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": params });
    let call = kition_kits::mcp::handle_in(&f.kits, &session, &message, options);
    let cancel = async {
        let waiting = told.with_extension("waiting");
        for _ in 0..2000 {
            if waiting.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(waiting.exists(), "no `file.list` came to the kit for 20 seconds");
        let notice = json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 7 } });
        assert!(kition_kits::mcp::handle_in(&f.kits, &session, &notice, options).await.is_none());
        std::fs::remove_file(&told).unwrap();
    };
    let both = async { tokio::join!(call, cancel) };
    tokio::time::timeout(std::time::Duration::from_secs(30), both).await.expect("the cancelled call ends");
    holder.release();
    let id = f.open().await;
    assert_eq!(f.held(&id).await, ["Added"]);
    assert!(f.save(&id).await.is_empty());
    assert_eq!(f.stored(), ["Added"]);
    f.kits.shutdown().await;
}

/// A document whose comments a save could not keep (another app held the store) is not clean: a run
/// that fails on it is taken back by undo alone, and where the undo leaves an edit behind the
/// document is not reopened from its file, which would drop the comments nothing has stored.
#[tokio::test]
async fn comments_a_save_did_not_keep_survive_a_run_that_fails_and_cannot_be_undone() {
    let f = Fixture::with_env("KITION_KIT_MOCK_THREADS=1 KITION_KIT_MOCK_UNDO=leave");
    f.commit(&["Stored"]);
    let id = f.open().await;
    f.comment(&id, "Added").await;
    let holder = kition_document_store::StoreLock::open(&f.root());
    assert!(holder.is_writer());
    assert!(f.save(&id).await.iter().any(|warning| warning.contains("another app")));
    let steps = json!([{ "command": "text.append", "params": { "text": " x" } }, { "command": "no.such" }]);
    let input = json!({ "path": FILE, "steps": steps });
    let answer = kition_kits::tools::call(&f.kits, "example_run", &input).await.expect("a kit tool");
    let failed = answer.expect_err("a failing step").structured();
    holder.release();
    let id = f.open().await;
    assert_eq!(f.held(&id).await, ["Added", "Stored"], "{failed}");
    f.kits.shutdown().await;
    assert_eq!(f.stored(), ["Added", "Stored"]);
}

/// The same document takes no batch of operations and commands: only reopening the file could take
/// its command back, and that would drop the comments nothing has stored.
#[tokio::test]
async fn a_mixed_batch_over_comments_a_save_did_not_keep_is_refused_before_it_runs() {
    let f = Fixture::new();
    f.commit(&["Stored"]);
    let id = f.open().await;
    f.comment(&id, "Added").await;
    let holder = kition_document_store::StoreLock::open(&f.root());
    assert!(f.save(&id).await.iter().any(|warning| warning.contains("another app")));
    let command = json!({ "op": "command", "id": "text.append", "params": { "text": " x" } });
    let input = json!({ "path": FILE, "ops": [command, command] });
    let answer = kition_kits::tools::call(&f.kits, "example_batch", &input).await.expect("a kit tool");
    let failed = answer.expect_err("refused").structured();
    assert!(failed["error"]["message"].as_str().unwrap_or_default().contains("comments"), "{failed}");
    holder.release();
    assert_eq!(f.held(&id).await, ["Added", "Stored"], "{failed}");
    f.kits.shutdown().await;
    assert_eq!(f.stored(), ["Added", "Stored"]);
}

/// A kit that can neither bring the stored comments in nor list a document's comments keeps none:
/// its save leaves the stored comments as they are and nothing pending, so a merge of a draft of
/// the file is not refused as `unsaved`.
#[tokio::test]
async fn a_kit_that_keeps_no_comments_leaves_nothing_pending() {
    let f = Fixture::with_threads("0");
    f.commit(&["Stored"]);
    f.file_draft("plan", "plan, drafted");
    let id = f.open().await;
    f.append(&id, " more").await;
    let warnings = f.save(&id).await;
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(f.stored(), ["Stored"], "the stored comments stay as they are");
    let merged = kition_kits::drafts::merge(&f.kits, FILE, true, None).await.unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
    assert_eq!(merged["merged"], true, "{merged}");
    assert_eq!(f.stored(), ["Stored"]);
    f.kits.shutdown().await;
}

/// Save As onto a file whose document data is stored: the file is written, the conflict on the
/// target's data is a warning of the save (its stored comments stay), and the document goes on at
/// the target without that keep being tried again.
#[tokio::test]
async fn save_as_onto_a_file_with_stored_data_warns_and_goes_on() {
    let f = Fixture::new();
    let target = "Other.example";
    f.commit_at(target, &["Theirs"]);
    let id = f.open().await;
    f.comment(&id, "Mine").await;
    let view = f.kits.save_as(Caller::Agent, "kit.example", &id, target, None).await.unwrap_or_else(|error| panic!("{error}"));
    assert!(view.warnings.iter().any(|warning| warning.contains("changed since") && warning.contains(target)), "{:?}", view.warnings);
    assert_eq!(view.path.as_deref(), Some(target));
    assert_eq!(std::fs::read_to_string(f.root().join(target)).unwrap(), "plan");
    assert_eq!(f.stored_at(target), ["Theirs"], "the target's stored comments stay");
    let again = f.kits.document(Caller::Agent, "kit.example", &id).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(again.path.as_deref(), Some(target));
    f.kits.shutdown().await;
    assert_eq!(f.stored_at(target), ["Theirs"]);
}

/// The comments an older Kition kept in `.kition/docs/` are there the first time a kit opens the file
/// without the app: the store is moved before the read, so the save keeps them.
#[tokio::test]
async fn comments_of_an_older_store_are_read_before_the_first_save() {
    let f = Fixture::new();
    f.commit(&["Stored"]);
    let kition = f.root().join(".kition");
    std::fs::rename(kition.join("data"), kition.join("docs")).unwrap();
    for entry in std::fs::read_dir(kition.join("docs")).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|extension| extension == "generation" || extension == "lock") {
            std::fs::remove_file(path).unwrap();
        } else if path.is_dir() {
            let meta = path.join("meta.json");
            let mut manifest: Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
            manifest.as_object_mut().unwrap().remove("generation").expect("a generation of today's store");
            std::fs::write(&meta, manifest.to_string()).unwrap();
        }
    }
    let id = f.open().await;
    assert_eq!(f.held(&id).await, ["Stored"]);
    f.comment(&id, "New").await;
    assert_eq!(f.save(&id).await, Vec::<String>::new());
    assert_eq!(f.stored(), ["New", "Stored"]);
    assert!(!kition.join("docs").exists());
    f.kits.shutdown().await;
}

/// A draft whose `draft.json` does not read is not "no draft": an edit makes no other over it, and
/// the person can still discard it.
#[tokio::test]
async fn a_draft_that_does_not_read_is_never_replaced() {
    let f = Fixture::new();
    let dir = f.kdm_state_draft().await;
    f.kits.shutdown().await;
    let draft = std::fs::read(dir.join("draft.kdm")).unwrap();
    std::fs::write(dir.join("draft.json"), "{\"version\": 1, \"mo").unwrap();
    let kits = f.kits.clone().with_headless_drafts();
    let step = json!({ "command": "text.append", "params": { "text": " again" } });
    let ran = kition_kits::tools::call(&kits, "example_run", &json!({ "path": FILE, "draft": true, "steps": [step] })).await;
    let refused = ran.unwrap_or_else(|| panic!("no tool")).err().map(|error| error.structured().to_string()).unwrap_or_default();
    assert!(refused.contains("does not read"), "{refused}");
    assert_eq!(std::fs::read(dir.join("draft.kdm")).unwrap(), draft, "the draft is as it was");
    assert_eq!(kition_kits::drafts::merge(&f.kits, FILE, false, None).await.expect_err("merged").code, "failed");
    let discarded = kition_kits::drafts::discard(&f.kits, FILE).await.unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!(discarded["discarded"], true, "{discarded}");
    assert!(!dir.exists());
}

/// A draft's base is the file as it is: a document with unsaved edits whose file another program
/// changed is not drafted, or the merge would put the older content over the newer file.
#[tokio::test]
async fn a_document_whose_file_changed_under_unsaved_edits_is_not_drafted() {
    let f = Fixture::new();
    let id = f.open().await;
    f.append(&id, " unsaved").await;
    let kits = f.kits.clone().with_headless_drafts();
    let call = || async {
        let step = json!({ "command": "text.append", "params": { "text": " drafted" } });
        kition_kits::tools::call(&kits, "example_run", &json!({ "path": FILE, "draft": true, "steps": [step] }))
            .await
            .unwrap_or_else(|| panic!("no tool"))
    };
    std::fs::write(f.root().join(FILE), "a newer plan").unwrap();
    let refused = call().await.err().map(|error| error.structured()).unwrap_or_default();
    assert_eq!(refused["error"]["code"], "conflict", "{refused}");
    assert!(kition_kits::drafts::list(&f.root()).is_empty(), "nothing of the refused draft stays");
    assert_eq!(std::fs::read_to_string(f.root().join(FILE)).unwrap(), "a newer plan");
    f.kits.shutdown().await;
}

/// The person merges or discards the draft they compared: one the agent edited since is refused.
#[tokio::test]
async fn a_draft_edited_since_its_comparison_is_neither_merged_nor_discarded() {
    let f = Fixture::new();
    f.kdm_state_draft().await;
    let compared = kition_kits::drafts::compare(&f.kits, FILE, false).await.unwrap_or_else(|error| panic!("{}", error.message));
    let seen = compared["version"].as_str().unwrap_or_else(|| panic!("no version: {compared}")).to_owned();
    f.kdm_state_draft().await;
    let refused = kition_kits::drafts::merge_version(&f.kits, FILE, Some(&seen), false, None).await.expect_err("merged another draft");
    assert_eq!((refused.code, refused.data), ("stale", Some(json!({ "changed": ["draft"] }))));
    let refused = kition_kits::drafts::discard_version(&f.kits, FILE, Some(&seen)).await.expect_err("discarded another draft");
    assert_eq!(refused.code, "stale");
    assert_eq!(std::fs::read_to_string(f.root().join(FILE)).unwrap(), "plan");
    // One whose manifest does not read is not the one they saw either; without a version it goes.
    let manifest = f.draft_manifest();
    let whole = std::fs::read(&manifest).unwrap();
    std::fs::write(&manifest, b"{").unwrap();
    let refused = kition_kits::drafts::discard_version(&f.kits, FILE, Some(&seen)).await.expect_err("discarded a draft nobody saw");
    assert_eq!(refused.code, "stale");
    std::fs::write(&manifest, whole).unwrap();
    let compared = kition_kits::drafts::compare(&f.kits, FILE, false).await.unwrap_or_else(|error| panic!("{}", error.message));
    let merged = kition_kits::drafts::merge_version(&f.kits, FILE, compared["version"].as_str(), false, None).await;
    assert_eq!(merged.unwrap_or_else(|error| panic!("{}", error.message))["merged"], true);
    assert_eq!(std::fs::read_to_string(f.root().join(FILE)).unwrap(), "plan drafted drafted");
    f.kits.shutdown().await;
}

/// regressions/issue-host-saves-over-the-content-it-read: another program wrote as many other bytes and gave the
/// file its time back, so the version is the one the editor read and the content is not.
#[test]
fn a_hosts_save_is_refused_over_other_content_than_it_names() {
    let f = Fixture::new();
    let file = f.root().join(FILE);
    let metadata = std::fs::metadata(&file).unwrap();
    let (stamp, time) = (kition_document_store::file_stamp(&metadata), metadata.modified().unwrap());
    let read = hex::encode(Sha256::digest("plan"));
    std::fs::write(&file, "PLAN").unwrap();
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(time).unwrap();

    let expected = ExpectedVersion { stamp: &stamp, of: kition_document_store::file_stamp };
    let save =
        |expected, sha256| f.kits.write_file(FILE, b"mine", FileWrite::Save { document: FILE, expected, sha256: Some(sha256), protects: false });
    for expected in [Some(expected), None] {
        let refused = save(expected, &read).unwrap_err();
        assert!(refused.to_string().contains("changed since"), "{refused}");
        assert_eq!(std::fs::read(&file).unwrap(), b"PLAN");
        assert_eq!(originals(&f), [""; 0], "it is asked before an original is kept");
    }
    let there = hex::encode(Sha256::digest("PLAN"));
    save(Some(expected), &there).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"mine");
    assert_eq!(originals(&f), [there.as_str()]);

    // Not there any more: it is not brought back.
    std::fs::remove_file(&file).unwrap();
    let mine = hex::encode(Sha256::digest("mine"));
    assert!(save(None, &mine).unwrap_err().to_string().contains("changed since"));
    assert!(!file.exists());
}

/// The SHA-256 of each original kept of the file.
fn originals(f: &Fixture) -> Vec<String> {
    f.store().originals(FILE).unwrap().list().unwrap().into_iter().map(|original| original.sha256).collect()
}

/// regressions/issue-host-saves-over-the-content-it-read: the other bytes come while the save is made, at the size
/// and with the time of the file that was there. The content is asked for again once the save's bytes are on the disk.
#[test]
fn a_file_put_there_while_a_save_is_made_is_left_when_the_save_names_the_content() {
    /// The file, and how often the save has asked for its version: once before it writes, and again after.
    static ASKED: std::sync::Mutex<Option<(PathBuf, u8)>> = std::sync::Mutex::new(None);
    fn stamp(metadata: &std::fs::Metadata) -> String {
        if let Some((file, asked)) = ASKED.lock().unwrap().as_mut() {
            *asked += 1;
            if *asked == 2 {
                let folder = file.parent().unwrap();
                assert!(std::fs::read_dir(folder).unwrap().any(|entry| std::fs::read(entry.unwrap().path()).is_ok_and(|bytes| bytes == b"mine")));
                let theirs = folder.join("theirs");
                std::fs::write(&theirs, "PLAN").unwrap();
                std::fs::File::options().write(true).open(&theirs).unwrap().set_modified(metadata.modified().unwrap()).unwrap();
                std::fs::rename(theirs, file).unwrap();
            }
        }
        kition_document_store::file_stamp(metadata)
    }
    let f = Fixture::new();
    let file = f.root().join(FILE);
    let read = stamp(&std::fs::metadata(&file).unwrap());
    *ASKED.lock().unwrap() = Some((file.clone(), 0));
    let content = hex::encode(Sha256::digest("plan"));
    let expected = Some(ExpectedVersion { stamp: &read, of: stamp });
    let saved = f.kits.write_file(FILE, b"mine", FileWrite::Save { document: FILE, expected, sha256: Some(&content), protects: false });
    let asked = ASKED.lock().unwrap().take().map(|(_, asked)| asked);
    assert!(saved.unwrap_err().to_string().contains("changed since"));
    assert_eq!(asked, Some(2));
    assert_eq!(std::fs::read(&file).unwrap(), b"PLAN");
    assert_eq!(originals(&f), [content], "the file the editor read was kept before that");
}

/// regressions/issue-new-file-like-a-deleted-one: a new file is a document of its own, also when a
/// deleted one had the same content, as two blank files have: it has neither its id nor its comments.
#[tokio::test]
async fn a_new_file_is_not_taken_for_a_deleted_one_with_the_same_content() {
    let f = Fixture::new();
    let blank = |path: &'static str| f.kits.create_at(Caller::Agent, path, Map::new());
    let first = blank("One.example").await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(first.path.as_deref(), Some("One.example"));
    f.commit_at("One.example", &["Of the first file"]);
    let store = f.store();
    let id = store.file_id("One.example").unwrap().unwrap();
    let content = std::fs::read(f.root().join("One.example")).unwrap();
    std::fs::remove_file(f.root().join("One.example")).unwrap();

    blank("Two.example").await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(std::fs::read(f.root().join("Two.example")).unwrap(), content, "both are blank");
    let own = store.recognize("Two.example").unwrap();
    assert!(own.is_some_and(|own| own != id), "the deleted file's id");
    assert_eq!(f.stored_at("Two.example"), Vec::<String>::new());
}
