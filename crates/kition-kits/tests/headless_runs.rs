// Copied from kition-sdk crates/kition-kits/tests/headless_runs.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `<prefix>_run` on a file the headless kit edits (no draft, no open editor), against the mock
//! kit: what other projects rely on when an agent edits files through `kition-kits-mcp`.
//!
//! - A run is atomic (KHP A53): when a step fails, the document and its file are as they were
//!   before the call, unsaved edits of earlier calls included; the error gives the failing step's
//!   `index`, lists the steps it rolled back (`rolledBack`), and answers `completed` empty.
//! - The run's target (A46, A54): the ids `<prefix>_inspect` lists for a part work in a run with
//!   that part as `target`, whatever part was current; with another `target` the same id reaches
//!   that part's object or fails, never the first part's. The mock's slides mode
//!   (`KITION_KIT_MOCK_PARTS=slides`) numbers objects per slide, so the same id is on every slide.
//! - Changes made outside the agent's calls (A56): the next inspect says so in `changedOutside`,
//!   the next run is refused once (`failed`, retryable) and changes nothing, and the run after it
//!   proceeds. A file the agent saved itself is not reported. With `--guard off` the run is not
//!   refused: it proceeds and its answer says what changed outside.
//! - `<prefix>_create` makes the missing folders of its path inside the workspace, and takes away
//!   the ones it made when the create fails; a folder that is a file, a hidden folder or a link out
//!   of the workspace is still refused.
//! - A file parameter is a path in the workspace (A29), whatever folder the document is in; the
//!   kit is given it as the document names files (`regressions/issue-files-by-workspace-path`).
//!
//! Cases: `sdk.agent.headless-runs/atomic-run`, `sdk.agent.headless-runs/run-target`,
//! `sdk.agent.headless-runs/changed-outside`, `sdk.agent.headless-runs/guard-off-outside`,
//! `sdk.agent.headless-runs/create-folders`.
//!
//! The mock kit executable is built with the workspace (`cargo build -p kition-kit-mock`); these
//! tests fail without it, so none passes without running.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use kition_kits::tools;
use kition_kits::{KitDefinition, KitManager};
use serde_json::{Value, json};

/// A kit `kit.<name>` editing `.<name>` files. Each test names its own kit: the tools find kits
/// by prefix in one registry per process.
fn kit(name: &str) -> &'static KitDefinition {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "creates": [{ "id": "mock.text", "extension": name }],
        "agent": { "prefix": name, "tools": "document" },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

#[path = "support/binary.rs"]
mod binary;
use binary::mock_binary;

/// A launcher that starts the mock kit as `kit.<name>` for `.<name>` files, with `env`
/// (`NAME=value …`) set for it.
fn as_kit(dir: &Path, mock: &Path, name: &str, env: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join(format!("kition-{name}-mock.sh"));
    std::fs::write(&script, format!("#!/bin/sh\nKITION_KIT_MOCK_AS=kit.{name}:{name} {env} exec '{}' \"$@\"\n", mock.display()))
        .unwrap_or_else(|err| panic!("{err}"));
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|err| panic!("{err}"));
    script
}

struct Fixture {
    kits: KitManager,
    workspace: tempfile::TempDir,
    _bin: tempfile::TempDir,
}

impl Fixture {
    /// The kit `name` (the mock with `env`) on a workspace holding `files` (name, text).
    fn new(name: &str, env: &str, files: &[(&str, &str)]) -> Option<Self> {
        let mock = mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
        let bin = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        for (file, text) in files {
            std::fs::write(workspace.path().join(file), text).unwrap_or_else(|err| panic!("{err}"));
        }
        let kits = KitManager::new(Some(workspace.path().to_path_buf()), vec![(kit(name), Some(as_kit(bin.path(), &mock, name, env)))]);
        Some(Self { kits, workspace, _bin: bin })
    }

    /// A tool's answer, or its error as the tool answers it (`{ error, …output }`).
    async fn call(&self, tool: &str, input: Value) -> Result<Value, Value> {
        // The fixture's kit offers agents no `<prefix>_batch` (`agent.batch` off): its operations run on
        // the environment's path, as kit-env runs them (only the route changed, owner decision P1).
        let answer = if tool.ends_with("_batch") {
            tools::call_as_environment(&self.kits, tool, &input, tools::CallOptions::default(), tools::process_agent()).await
        } else {
            tools::call(&self.kits, tool, &input).await
        };
        match answer {
            Some(Ok(output)) => Ok(output.output),
            Some(Err(error)) => Err(error.structured()),
            None => panic!("{tool} is not a kit tool"),
        }
    }

    /// A tool's answer with the server's call options `options`.
    async fn ok_with(&self, tool: &str, input: Value, options: tools::CallOptions) -> Value {
        match tools::call_with(&self.kits, tool, &input, options).await {
            Some(Ok(output)) => output.output,
            Some(Err(error)) => panic!("{tool}: {}", error.structured()),
            None => panic!("{tool} is not a kit tool"),
        }
    }

    async fn ok(&self, tool: &str, input: Value) -> Value {
        self.call(tool, input).await.unwrap_or_else(|error| panic!("{tool}: {error}"))
    }

    async fn refused(&self, tool: &str, input: Value) -> Value {
        match self.call(tool, input).await {
            Err(error) => error,
            Ok(answer) => panic!("{tool} was expected to fail: {answer}"),
        }
    }

    fn file(&self, path: &str) -> PathBuf {
        self.workspace.path().join(path)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.file(path)).unwrap_or_else(|err| panic!("{err}"))
    }

    fn modified(&self, path: &str) -> SystemTime {
        std::fs::metadata(self.file(path)).and_then(|meta| meta.modified()).unwrap_or_else(|err| panic!("{err}"))
    }

    /// Writes `text` to `path` as someone other than the agent would, and sets its modification
    /// time to `at`, so the change is seen whatever the file system's time resolution.
    fn write_outside(&self, path: &str, text: &str, at: SystemTime) {
        let file = self.file(path);
        std::fs::write(&file, text).unwrap_or_else(|err| panic!("{err}"));
        let handle = std::fs::File::options().write(true).open(&file).unwrap_or_else(|err| panic!("{err}"));
        handle.set_modified(at).unwrap_or_else(|err| panic!("{err}"));
    }

    async fn shutdown(self) {
        self.kits.shutdown().await;
    }
}

fn append(text: &str) -> Value {
    json!({ "command": "text.append", "params": { "text": text } })
}

/// A step the mock refuses: `text.append` takes a non-empty `text`.
fn failing_step() -> Value {
    json!({ "command": "text.append", "params": { "text": "" } })
}

/// The commands of `steps`, as an answer lists them.
fn commands(steps: &Value) -> Vec<&str> {
    steps.as_array().map(|steps| steps.iter().filter_map(|step| step["command"].as_str()).collect()).unwrap_or_default()
}

// ---- A53: a run is atomic ----

#[tokio::test]
async fn atomic_a_failing_run_leaves_a_clean_document_and_its_file_as_they_were() {
    let Some(f) = Fixture::new("atomic", "", &[("a.atomic", "hello")]) else { return };
    let path = "a.atomic";
    let before = f.ok("atomic_inspect", json!({ "path": path })).await;
    let modified = f.modified(path);

    let failed = f.refused("atomic_run", json!({ "path": path, "steps": [append(" one"), append(" two"), failing_step(), append(" four")] })).await;
    assert_eq!(failed["error"]["code"], "invalid-params", "{failed}");
    assert_eq!(failed["error"]["index"], 2, "the failing step's index: {failed}");
    assert_eq!(commands(&failed["rolledBack"]), ["text.append", "text.append"], "the steps before it were rolled back: {failed}");
    assert_eq!(failed["completed"], json!([]), "{failed}");
    assert_eq!(failed["saved"], false, "{failed}");

    assert_eq!(f.read(path), "hello", "nothing was saved");
    assert_eq!(f.modified(path), modified, "the file was not written");
    let after = f.ok("atomic_inspect", json!({ "path": path })).await;
    assert_eq!(after, before, "the document is as it was before the call");

    // A correct run after it succeeds and is saved.
    let ran = f.ok("atomic_run", json!({ "path": path, "steps": [append(" again")] })).await;
    assert_eq!(ran["saved"], true, "{ran}");
    assert_eq!(commands(&ran["completed"]), ["text.append"], "{ran}");
    assert_eq!(f.read(path), "hello again");
    f.shutdown().await;
}

#[tokio::test]
async fn atomic_a_run_whose_first_step_fails_changes_nothing() {
    let Some(f) = Fixture::new("first", "", &[("a.first", "hello")]) else { return };
    let path = "a.first";
    let before = f.ok("first_inspect", json!({ "path": path })).await;

    let failed = f.refused("first_run", json!({ "path": path, "steps": [failing_step(), append(" two")] })).await;
    assert_eq!(failed["error"]["code"], "invalid-params", "{failed}");
    assert_eq!(failed["error"]["index"], 0, "{failed}");
    assert_eq!(failed["rolledBack"], json!([]), "nothing ran before it: {failed}");
    assert_eq!(failed["completed"], json!([]), "{failed}");

    assert_eq!(f.read(path), "hello");
    assert_eq!(f.ok("first_inspect", json!({ "path": path })).await, before);
    f.shutdown().await;
}

#[tokio::test]
async fn atomic_a_failing_run_keeps_the_unsaved_edits_of_earlier_runs_and_drops_its_own() {
    let Some(f) = Fixture::new("unsaved", "", &[("a.unsaved", "hello")]) else { return };
    let path = "a.unsaved";
    let kept = f.ok("unsaved_run", json!({ "path": path, "steps": [append(" kept")], "save": false })).await;
    assert_eq!(kept["saved"], false, "{kept}");
    let note = kept["note"].as_str().unwrap_or_default();
    assert!(note.contains("the next call that saves") && note.contains("edit.undo"), "the answer says the edit stays and is saved later: {kept}");
    assert_eq!(f.read(path), "hello", "an unsaved run does not write the file");
    let before = f.ok("unsaved_inspect", json!({ "path": path })).await;
    assert_eq!(before["details"]["text"], "hello kept", "{before}");
    assert_eq!(before["dirty"], true, "{before}");

    let failed = f.refused("unsaved_run", json!({ "path": path, "steps": [append(" lost"), append(" too"), failing_step()] })).await;
    assert_eq!(failed["error"]["index"], 2, "{failed}");
    assert_eq!(commands(&failed["rolledBack"]), ["text.append", "text.append"], "{failed}");
    assert_eq!(failed["completed"], json!([]), "{failed}");
    assert_eq!(failed["saved"], false, "{failed}");

    assert_eq!(f.read(path), "hello", "nothing was saved");
    let after = f.ok("unsaved_inspect", json!({ "path": path })).await;
    assert_eq!(after, before, "the earlier unsaved edit is still there and the failed run's steps are gone");

    // Saving now writes the earlier edit and nothing of the failed run.
    f.ok("unsaved_run", json!({ "path": path, "steps": [append("!")] })).await;
    assert_eq!(f.read(path), "hello kept!");
    f.shutdown().await;
}

/// An unsaved run is not a trial that goes away with the session: closing the session writes it, as
/// it writes all unsaved work, and the answer says so and how to drop it. An undone one is dropped.
#[tokio::test]
async fn an_unsaved_run_is_written_when_the_session_ends_unless_it_was_undone() {
    let Some(f) = Fixture::new("parting", "", &[("kept.parting", "hello"), ("dropped.parting", "hello")]) else { return };
    let kept = f.ok("parting_run", json!({ "path": "kept.parting", "steps": [append(" kept")], "save": false })).await;
    assert!(kept["note"].as_str().is_some_and(|note| note.contains("when this session ends") && note.contains("edit.undo")), "{kept}");
    f.ok("parting_run", json!({ "path": "dropped.parting", "steps": [append(" lost")], "save": false })).await;
    f.ok("parting_run", json!({ "path": "dropped.parting", "steps": [{ "command": "edit.undo", "params": {} }], "save": false })).await;
    assert_eq!((f.read("kept.parting"), f.read("dropped.parting")), ("hello".to_owned(), "hello".to_owned()), "neither is written yet");
    f.kits.shutdown().await;
    assert_eq!((f.read("kept.parting"), f.read("dropped.parting")), ("hello kept".to_owned(), "hello".to_owned()));
}

/// A failed run on a saved document takes back only its own steps: the undo history of the calls
/// before it stays, so the agent can still undo an earlier, saved edit (KHP A53: the session's
/// document is as it was).
#[tokio::test]
async fn atomic_a_failing_run_on_a_saved_document_keeps_the_undo_history_of_earlier_calls() {
    let Some(f) = Fixture::new("history", "", &[("a.history", "hello")]) else { return };
    let path = "a.history";
    f.ok("history_run", json!({ "path": path, "steps": [append(" one")] })).await;
    let before = f.ok("history_inspect", json!({ "path": path })).await;
    assert_eq!((before["dirty"].clone(), before["canUndo"].clone()), (json!(false), json!(true)), "{before}");
    let modified = f.modified(path);

    let failed = f.refused("history_run", json!({ "path": path, "steps": [append(" two"), failing_step()] })).await;
    assert_eq!(commands(&failed["rolledBack"]), ["text.append"], "{failed}");
    assert_eq!(failed["document"]["dirty"], false, "{failed}");
    assert_eq!(failed["document"]["canUndo"], true, "the earlier call's edit can still be undone: {failed}");
    assert_eq!((f.read(path), f.modified(path)), ("hello one".to_owned(), modified), "the file was not written");
    let after = f.ok("history_inspect", json!({ "path": path })).await;
    assert_eq!(after, before, "the document is as it was before the call, its undo history too");

    let undone = f.ok("history_run", json!({ "path": path, "steps": [{ "command": "edit.undo" }] })).await;
    assert_eq!(f.read(path), "hello", "the earlier call's edit was undone and saved: {undone}");
    f.shutdown().await;
}

/// Each step of a run is one undoable command, as every kit's writing format says: after a run of
/// two, one undo takes back the second only, and another the first.
#[tokio::test]
async fn an_undo_takes_back_one_command_of_a_run_not_the_run() {
    let Some(f) = Fixture::new("undosteps", "", &[("a.undosteps", "hello")]) else { return };
    let path = "a.undosteps";
    let undo = json!({ "path": path, "steps": [{ "command": "edit.undo" }] });
    f.ok("undosteps_run", json!({ "path": path, "steps": [append(" one"), append(" two")] })).await;
    f.ok("undosteps_run", undo.clone()).await;
    assert_eq!(f.read(path), "hello one", "the last command alone");
    f.ok("undosteps_run", undo).await;
    assert_eq!(f.read(path), "hello", "then the one before it");
    f.shutdown().await;
}

// ---- R2: a failed run's report says only what was verified ----

/// A document with an unsaved edit (` kept`), then a run that appends twice and fails: the error.
async fn failed_over_unsaved(f: &Fixture, name: &str) -> Value {
    let path = format!("a.{name}");
    f.ok(&format!("{name}_run"), json!({ "path": path, "steps": [append(" kept")], "save": false })).await;
    f.refused(&format!("{name}_run"), json!({ "path": path, "steps": [append(" a"), append(" b"), failing_step()] })).await
}

/// A save whose answer was lost after the kit wrote the file: whether it saved is not known, so
/// nothing is rolled back (the file may hold the steps), the steps stay listed as `completed`,
/// `saved` is not known, and the call is not to be retried (the steps would run twice).
#[tokio::test]
async fn a_save_that_may_have_written_is_not_rolled_back_nor_retried() {
    let Some(f) = Fixture::new("savelost", "KITION_KIT_MOCK_SAVE_FAILS=after-write", &[("a.savelost", "hello")]) else { return };
    let failed = f.refused("savelost_run", json!({ "path": "a.savelost", "steps": [append(" x")] })).await;
    assert!(failed.get("rolledBack").is_none(), "{failed}");
    assert_eq!(commands(&failed["completed"]), ["text.append"], "{failed}");
    assert_eq!(failed["saved"], Value::Null, "{failed}");
    assert!(failed["error"].get("retryable").is_none(), "{failed}");
    assert!(failed["error"]["message"].as_str().unwrap_or_default().contains("is not known"), "{failed}");
    assert_eq!(f.read("a.savelost"), "hello x", "the kit wrote the file");
    f.shutdown().await;
}

/// An undo that leaves an edit behind: the document's changes since its version before the call
/// are not empty, so the steps are not called rolled back, nor completed.
#[tokio::test]
async fn rollback_an_undo_that_leaves_an_edit_behind_is_not_called_rolled_back() {
    let Some(f) = Fixture::new("leaves", "KITION_KIT_MOCK_UNDO=leave", &[("a.leaves", "hello")]) else { return };
    let failed = failed_over_unsaved(&f, "leaves").await;
    assert!(failed.get("rolledBack").is_none() && failed.get("completed").is_none(), "{failed}");
    let message = failed["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("not all rolled back"), "{message}");
    assert_eq!(failed["saved"], false, "{failed}");
    f.shutdown().await;
}

/// History that does not reach back to the version before the call (`changes: null`), or an
/// answer that is not a change set: whether the run was rolled back is not known, and it says so.
#[tokio::test]
async fn rollback_that_cannot_be_verified_is_not_known() {
    for (name, changes) in [("unreach", "unavailable"), ("malform", "malformed")] {
        let file = format!("a.{name}");
        let Some(f) = Fixture::new(name, &format!("KITION_KIT_MOCK_CHANGES={changes}"), &[(file.as_str(), "hello")]) else { return };
        let failed = failed_over_unsaved(&f, name).await;
        assert!(failed.get("rolledBack").is_none() && failed.get("completed").is_none(), "{name}: {failed}");
        let message = failed["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("is not known"), "{name}: {message}");
        f.shutdown().await;
    }
}

/// One undo takes the run's two steps back (a kit that groups edits), and an earlier call's edit is
/// still in the undo history: the state the undo left is verified against the version before the
/// call after each undo, and the rollback stops there, so the earlier edit survives.
#[tokio::test]
async fn rollback_one_undo_that_takes_back_two_steps_is_verified_back() {
    let Some(f) = Fixture::new("grouped", "KITION_KIT_MOCK_UNDO=grouped", &[("a.grouped", "hello")]) else { return };
    let failed = failed_over_unsaved(&f, "grouped").await;
    assert_eq!(commands(&failed["rolledBack"]), ["text.append", "text.append"], "{failed}");
    assert_eq!(failed["completed"], json!([]), "{failed}");
    let after = f.ok("grouped_inspect", json!({ "path": "a.grouped" })).await;
    assert_eq!(after["details"]["text"], "hello kept", "{after}");
    f.shutdown().await;
}

/// An undo that ran but after which the document could not be read counts as made: the rollback
/// goes on, reads the document again and verifies it.
#[tokio::test]
async fn rollback_an_undo_whose_read_failed_still_counts() {
    let Some(f) = Fixture::new("unreadundo", "KITION_KIT_MOCK_DESCRIBE_FAILS=after-undo", &[("a.unreadundo", "hello")]) else { return };
    let failed = failed_over_unsaved(&f, "unreadundo").await;
    assert_eq!(commands(&failed["rolledBack"]), ["text.append", "text.append"], "{failed}");
    assert_eq!(failed["completed"], json!([]), "{failed}");
    let after = f.ok("unreadundo_inspect", json!({ "path": "a.unreadundo" })).await;
    assert_eq!(after["details"]["text"], "hello kept", "{after}");
    f.shutdown().await;
}

/// An undo that takes both steps back but after which the document could not be read: the document is
/// read again and verified before another undo, which would take back the edit of an earlier call.
#[tokio::test]
async fn rollback_an_unread_undo_that_took_both_steps_back_is_the_last_one() {
    let env = "KITION_KIT_MOCK_UNDO=grouped KITION_KIT_MOCK_DESCRIBE_FAILS=after-undo";
    let Some(f) = Fixture::new("unreadgrouped", env, &[("a.unreadgrouped", "hello")]) else { return };
    let failed = failed_over_unsaved(&f, "unreadgrouped").await;
    assert_eq!(commands(&failed["rolledBack"]), ["text.append", "text.append"], "{failed}");
    let after = f.ok("unreadgrouped_inspect", json!({ "path": "a.unreadgrouped" })).await;
    assert_eq!(after["details"]["text"], "hello kept", "{after}");
    f.shutdown().await;
}

/// A step that ran but after which the document could not be read is one of the run's steps: it is
/// rolled back with them, never left in the document uncounted.
#[tokio::test]
async fn rollback_a_step_whose_read_failed_is_rolled_back() {
    let Some(f) = Fixture::new("unreadstep", "KITION_KIT_MOCK_DESCRIBE_FAILS=after-append", &[("a.unreadstep", "hello")]) else { return };
    let failed = f.refused("unreadstep_run", json!({ "path": "a.unreadstep", "steps": [append(" x"), append(" y")] })).await;
    assert_eq!(failed["error"]["index"], 0, "{failed}");
    assert_eq!(commands(&failed["rolledBack"]), ["text.append"], "the step that ran: {failed}");
    let after = f.ok("unreadstep_inspect", json!({ "path": "a.unreadstep" })).await;
    assert_eq!(after["details"]["text"], "hello", "{after}");
    assert_eq!(f.read("a.unreadstep"), "hello");
    f.shutdown().await;
}

/// With `basis`, the steps' parameter schemas are checked before the run, and the earliest step's
/// refusal is answered (C7): step 0's `params` that are not an object before step 1's member the
/// command's closed schema does not name.
#[tokio::test]
async fn with_basis_the_earliest_steps_refusal_is_answered() {
    let Some(f) = Fixture::new("basisearly", "", &[("a.basisearly", "hello")]) else { return };
    let path = "a.basisearly";
    let first = f.ok("basisearly_run", json!({ "path": path, "steps": [append(" one")] })).await;
    let steps = json!([{ "command": "text.append", "params": 5 }, { "command": "text.append", "params": { "text": "x", "bogus": 1 } }]);
    let refused = f.refused("basisearly_run", json!({ "path": path, "basis": first["revision"], "steps": steps })).await;
    assert_eq!(refused["error"]["index"], 0, "{refused}");
    assert!(refused["error"]["message"].as_str().unwrap_or_default().contains("`params` is 5"), "{refused}");
    assert_eq!(f.read(path), "hello one", "nothing ran");
    f.shutdown().await;
}

/// The journal's sequence number in a revision (`<tag><seq>`).
fn seq(revision: &Value) -> u64 {
    let text = revision.as_str().unwrap_or_else(|| panic!("no revision: {revision}"));
    text.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or_else(|_| panic!("{text}"))
}

/// A run whose save happened and whose read after it failed: the error says the file was saved,
/// lists the steps as completed, is not retryable (they would run twice), and the journal records
/// them (the next run's revision counts the failed run's write).
#[tokio::test]
async fn a_run_saved_then_not_read_says_saved_is_not_retried_and_is_journaled() {
    let Some(f) = Fixture::new("savedunread", "KITION_KIT_MOCK_DESCRIBE_FAILS=after-save", &[("a.savedunread", "hello")]) else { return };
    let path = "a.savedunread";
    let first = f.ok("savedunread_run", json!({ "path": path, "steps": [append(" one")], "save": false })).await;
    let before = seq(&first["revision"]);
    let failed = f.refused("savedunread_run", json!({ "path": path, "steps": [append(" two")] })).await;
    assert_eq!(failed["saved"], true, "{failed}");
    assert_eq!(commands(&failed["completed"]), ["text.append"], "{failed}");
    assert!(failed["error"].get("retryable").is_none(), "a saved run is not retried: {failed}");
    assert!(failed["error"]["message"].as_str().is_some_and(|message| message.contains("saved")), "{failed}");
    assert_eq!(f.read(path), "hello one two", "the file holds the steps");
    // Not saved: the mock fails the read after every save.
    let next = f.ok("savedunread_run", json!({ "path": path, "steps": [append(" three")], "save": false })).await;
    assert_eq!(seq(&next["revision"]), before + 2, "the failed run's steps are in the journal: {next}");
    f.shutdown().await;
}

/// A save whose read after it timed out stays a timeout (`kition serve`'s `call_timeout`, the run's
/// `timeout`) and says the file was saved; the run's error is not retryable.
#[tokio::test]
async fn a_save_whose_read_timed_out_stays_a_timeout() {
    let Some(mock) = mock_binary() else { return };
    let bin = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(workspace.path().join("a.hangsave"), "hello").unwrap_or_else(|err| panic!("{err}"));
    let limits =
        kition_kits::control::Limits { call_timeout: Duration::from_secs(2), idle_timeout: Duration::from_secs(60), memory_limit_bytes: None };
    let launcher = as_kit(bin.path(), &mock, "hangsave", "KITION_KIT_MOCK_DESCRIBE_FAILS=hang-after-save");
    let kits = KitManager::new(Some(workspace.path().to_path_buf()), vec![(kit("hangsave"), Some(launcher))])
        .with_limits(limits)
        .unwrap_or_else(|why| panic!("{why}"));
    let view = kits.open(kition_kits::Caller::Agent, "a.hangsave").await.unwrap_or_else(|error| panic!("{error}"));
    let params = serde_json::Map::from_iter([("text".to_owned(), json!(" one"))]);
    kits.execute(kition_kits::Caller::Agent, view.kit_id, &view.document_id, "text.append", params).await.unwrap_or_else(|error| panic!("{error}"));
    let error = kits.save(kition_kits::Caller::Agent, view.kit_id, &view.document_id).await.expect_err("the read after the save hangs");
    assert!(matches!(&error, kition_kits::KitError::Saved(inner) if matches!(**inner, kition_kits::KitError::Timeout { .. })), "{error:?}");
    let rpc = kition_kits::serve::service_error(&error);
    assert_eq!(rpc.code, -32051, "{rpc:?}");
    let data = rpc.data.unwrap_or_default();
    assert_eq!((data["reason"].clone(), data["saved"].clone()), (json!("call_timeout"), json!(true)), "{data}");
    assert_eq!(std::fs::read_to_string(workspace.path().join("a.hangsave")).unwrap_or_default(), "hello one");
    let failed = match tools::call(&kits, "hangsave_run", &json!({ "path": "a.hangsave", "steps": [append(" two")] })).await {
        Some(Err(error)) => error.structured(),
        other => panic!("the run was expected to fail: {:?}", other.map(|answer| answer.map(|output| output.output))),
    };
    assert_eq!((failed["error"]["code"].clone(), failed["saved"].clone()), (json!("timeout"), json!(true)), "{failed}");
    assert!(failed["error"].get("retryable").is_none(), "{failed}");
    kits.shutdown().await;
}

// ---- A46, A54: the run's target ----

/// Two slides: `s1`, `s2` on the first, `s1`, `s2`, `s3` on the second.
const DECK: &str = "a1|a2\nb1|b2|b3";

/// The ids `inspect` lists for the part of `target`.
async fn listed_ids(f: &Fixture, tool: &str, path: &str, target: Value) -> Vec<String> {
    let answer = f.ok(tool, json!({ "path": path, "target": target })).await;
    let shapes = answer["part"]["shapes"].as_array().unwrap_or_else(|| panic!("inspect lists the part's objects: {answer}"));
    shapes.iter().filter_map(|shape| shape["id"].as_str().map(str::to_owned)).collect()
}

fn set_text(id: &str, text: &str) -> Value {
    json!({ "command": "shape.text", "params": { "id": id, "text": text } })
}

#[tokio::test]
async fn target_ids_inspect_lists_for_a_part_work_in_a_run_on_that_part_whatever_part_was_current() {
    let Some(f) = Fixture::new("deck", "KITION_KIT_MOCK_PARTS=slides", &[("a.deck", DECK)]) else { return };
    let path = "a.deck";
    assert_eq!(listed_ids(&f, "deck_inspect", path, json!({ "slide": 1 })).await, ["s1", "s2"]);
    // Inspecting the second slide leaves it current; the run still acts on the first.
    assert_eq!(listed_ids(&f, "deck_inspect", path, json!({ "slide": 2 })).await, ["s1", "s2", "s3"]);
    let ran = f.ok("deck_run", json!({ "path": path, "target": { "slide": 1 }, "steps": [set_text("s2", "A2")] })).await;
    assert_eq!(ran["saved"], true, "{ran}");
    assert_eq!(f.read(path), "a1|A2\nb1|b2|b3", "the first slide's s2 changed");

    // The same id with the other part as the target reaches that part's object, not the first's.
    f.ok("deck_run", json!({ "path": path, "target": { "slide": 2 }, "steps": [set_text("s2", "B2")] })).await;
    assert_eq!(f.read(path), "a1|A2\nb1|B2|b3", "the second slide's s2 changed, the first slide's kept its text");

    // By the part's stable id as well.
    f.ok("deck_run", json!({ "path": path, "target": { "slideId": 101 }, "steps": [set_text("s1", "A1")] })).await;
    f.ok("deck_run", json!({ "path": path, "target": { "slideId": 102 }, "steps": [set_text("s1", "B1")] })).await;
    assert_eq!(f.read(path), "A1|A2\nB1|B2|b3");
    f.shutdown().await;
}

#[tokio::test]
async fn target_an_id_the_target_part_lacks_fails_loudly_and_never_reaches_another_part() {
    let Some(f) = Fixture::new("slides", "KITION_KIT_MOCK_PARTS=slides", &[("a.slides", DECK)]) else { return };
    let path = "a.slides";
    // `s3` is listed for the second slide only; make the second slide current first.
    assert_eq!(listed_ids(&f, "slides_inspect", path, json!({ "slide": 2 })).await, ["s1", "s2", "s3"]);
    let failed = f.refused("slides_run", json!({ "path": path, "target": { "slide": 1 }, "steps": [set_text("s3", "X")] })).await;
    assert_eq!(failed["error"]["index"], 0, "{failed}");
    assert!(failed["error"]["message"].as_str().is_some_and(|message| message.contains("s3")), "the error names the id: {failed}");
    assert_eq!(f.read(path), DECK, "neither slide changed");

    // A part past the end is an error, never the part that was current.
    let missing = f.refused("slides_run", json!({ "path": path, "target": { "slide": 3 }, "steps": [set_text("s1", "X")] })).await;
    assert!(missing["error"]["code"].is_string(), "{missing}");
    assert_eq!(f.read(path), DECK, "nothing changed");
    let inspected = f.ok("slides_inspect", json!({ "path": path })).await;
    assert_eq!(inspected["details"]["text"], DECK, "{inspected}");
    f.shutdown().await;
}

// ---- A56: changes made outside the agent's calls ----

/// A modification time no write of this test makes: an hour before the file's own.
fn earlier(f: &Fixture, path: &str) -> SystemTime {
    f.modified(path) - Duration::from_secs(3600)
}

#[tokio::test]
async fn outside_a_file_the_agent_saved_itself_is_not_reported_as_changed_outside() {
    let Some(f) = Fixture::new("own", "", &[("a.own", "hello")]) else { return };
    let path = "a.own";
    f.ok("own_inspect", json!({ "path": path })).await;
    f.ok("own_run", json!({ "path": path, "steps": [append(" mine")] })).await;
    assert_eq!(f.read(path), "hello mine");
    let inspected = f.ok("own_inspect", json!({ "path": path })).await;
    assert!(inspected.get("changedOutside").is_none(), "the agent's own save is no outside change: {inspected}");
    let ran = f.ok("own_run", json!({ "path": path, "steps": [append("!")] })).await;
    assert!(ran.get("changedOutside").is_none(), "{ran}");
    assert_eq!(f.read(path), "hello mine!");
    f.shutdown().await;
}

#[tokio::test]
async fn outside_the_next_inspect_after_a_change_outside_says_so_once() {
    let Some(f) = Fixture::new("seen", "", &[("a.seen", "hello")]) else { return };
    let path = "a.seen";
    let first = f.ok("seen_inspect", json!({ "path": path })).await;
    assert!(first.get("changedOutside").is_none(), "{first}");

    f.write_outside(path, "someone else's text", earlier(&f, path));
    let noticed = f.ok("seen_inspect", json!({ "path": path })).await;
    assert_eq!(noticed["changedOutside"]["path"], path, "{noticed}");
    // Looking again shows the file as it now is, not the document as the kit read it before.
    assert_eq!(noticed["details"]["text"], "someone else's text", "{noticed}");
    assert_eq!(noticed["changedOutside"]["was"], "5 characters", "{noticed}");
    assert_eq!(noticed["changedOutside"]["now"], "19 characters", "{noticed}");
    assert_eq!(f.read(path), "someone else's text", "inspect changes nothing");

    let again = f.ok("seen_inspect", json!({ "path": path })).await;
    assert!(again.get("changedOutside").is_none(), "said once: {again}");
    f.shutdown().await;
}

#[tokio::test]
async fn outside_the_next_run_after_a_change_outside_is_refused_once_and_the_one_after_proceeds() {
    let Some(f) = Fixture::new("outside", "", &[("a.outside", "hello")]) else { return };
    let path = "a.outside";
    f.ok("outside_run", json!({ "path": path, "steps": [append(" mine")] })).await;
    assert_eq!(f.read(path), "hello mine");

    let theirs = "someone else's text";
    let at = earlier(&f, path);
    f.write_outside(path, theirs, at);
    let refused = f.refused("outside_run", json!({ "path": path, "steps": [append(" again")] })).await;
    assert_eq!(refused["error"]["code"], "failed", "{refused}");
    assert_eq!(refused["error"]["retryable"], true, "{refused}");
    assert_eq!(refused["changedOutside"]["path"], path, "{refused}");
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("changed outside") && message.contains("Nothing was run"), "{message}");
    assert_eq!(f.read(path), theirs, "the refused run changed nothing");
    assert_eq!(f.modified(path), at, "the refused run wrote nothing");

    // Refused once: the same run again proceeds, on the file as it now is.
    let ran = f.ok("outside_run", json!({ "path": path, "steps": [append(" again")] })).await;
    assert_eq!(ran["saved"], true, "{ran}");
    assert_eq!(f.read(path), format!("{theirs} again"), "the run kept the change made outside and added its own");
    f.shutdown().await;
}

#[tokio::test]
async fn outside_with_guard_off_the_next_run_proceeds_and_says_what_changed_outside() {
    let Some(f) = Fixture::new("unguarded", "", &[("a.unguarded", "hello")]) else { return };
    let path = "a.unguarded";
    let off = tools::CallOptions { guard: tools::Guard::Off, ..tools::CallOptions::default() };
    f.ok_with("unguarded_run", json!({ "path": path, "steps": [append(" mine")] }), off).await;

    let theirs = "someone else's text";
    let at = earlier(&f, path);
    f.write_outside(path, theirs, at);
    let ran = f.ok_with("unguarded_run", json!({ "path": path, "steps": [append(" again")] }), off).await;
    assert_eq!(ran["changedOutside"]["path"], path, "the run says what changed outside: {ran}");
    assert_eq!(f.read(path), format!("{theirs} again"), "the run kept the change made outside and added its own");

    let next = f.ok_with("unguarded_run", json!({ "path": path, "steps": [append("!")] }), off).await;
    assert!(next.get("changedOutside").is_none(), "said once: {next}");
    f.shutdown().await;
}

// ---- `<prefix>_create` of a kind, and from a template (KHP A41) ----

/// regressions/issue-create-kind-from
#[tokio::test]
async fn create_takes_the_kind_its_manifest_names_and_a_template_to_start_from() {
    let Some(f) = Fixture::new("made", "KITION_KIT_MOCK_TEMPLATES=1", &[("lease.mocktpl", "Terms\nMACRO\nEnd"), ("notes.txt", "not the kit's")])
    else {
        return;
    };
    let created = f.ok("made_create", json!({ "path": "blank.made", "kind": "mock.text" })).await;
    assert_eq!(created["files"][0]["path"], "blank.made", "{created}");
    let refused = f.refused("made_create", json!({ "path": "other.made", "kind": "slides" })).await;
    assert_eq!(refused["error"]["code"], "invalid-params", "{refused}");
    assert!(refused["error"]["message"].as_str().is_some_and(|said| said.contains("\"mock.text\"")), "{refused}");

    let made = f.ok("made_create", json!({ "path": "flats/four.made", "from": "lease.mocktpl" })).await;
    assert_eq!(f.read("flats/four.made"), "Terms\nEnd", "the template's content, in the folder made for it");
    assert_eq!(made["files"][0]["path"], "flats/four.made", "{made}");
    let bytes = std::fs::read(f.file("flats/four.made")).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(made["files"][0]["version"], hex::encode(<sha2::Sha256 as sha2::Digest>::digest(bytes)), "{made}");
    assert_eq!(made["document"]["warnings"], json!(["A mock document has no macros; they were left out."]), "{made}");
    let next = f.ok("made_create", json!({ "path": "flats/four.made", "from": "lease.mocktpl" })).await;
    assert_eq!(next["files"][0]["path"], "flats/four 2.made", "a file is never replaced: {next}");
    let edited = f
        .ok(
            "made_run",
            json!({ "path": "flats/four.made", "basis": made["revision"], "steps": [{ "command": "text.append", "params": { "text": "!" } }] }),
        )
        .await;
    assert_eq!(edited["saved"], true, "its revision is the basis of the first edit: {edited}");
    assert_eq!(f.read("lease.mocktpl"), "Terms\nMACRO\nEnd", "the template is as it was");

    // Refused with its reason, and nothing written, the folders included.
    for (input, code) in [
        (json!({ "path": "new/a.made", "from": "notes.txt" }), "unsupported"),
        (json!({ "path": "new/a.made", "from": "absent.mocktpl" }), "invalid-params"),
        (json!({ "path": "new/a.made", "from": ".kition/x.mocktpl" }), "not-allowed"),
        (json!({ "path": "new/a.made", "from": "../x.mocktpl" }), "not-allowed"),
        (json!({ "path": "new/a.made", "from": 3 }), "invalid-params"),
        (json!({ "path": "new/a.made", "from": "lease.mocktpl", "size": { "width": 10, "height": 10 } }), "invalid-params"),
    ] {
        let refused = f.refused("made_create", input.clone()).await;
        assert_eq!(refused["error"]["code"], code, "{input}: {refused}");
        assert!(!f.file("new").exists(), "{input}");
    }
    f.shutdown().await;

    let Some(f) = Fixture::new("notpl", "", &[("a.notpl", "text")]) else { return };
    let refused = f.refused("notpl_create", json!({ "path": "b.notpl", "from": "a.notpl" })).await;
    assert_eq!(refused["error"]["code"], "unsupported", "a kit that makes nothing from templates: {refused}");
    f.shutdown().await;
}

/// regressions/issue-create-basis-others
#[tokio::test]
async fn a_new_file_s_revision_is_the_one_the_next_call_starts_from() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let library = dir.path().join("library");
    std::fs::write(&library, "alpha").unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(dir.path().join("library.registered"), "").unwrap_or_else(|err| panic!("{err}"));
    let Some(f) = Fixture::new("drawson", &format!("KITION_KIT_MOCK_INPUT='{}'", library.display()), &[]) else { return };

    let created = f.ok("drawson_create", json!({ "path": "a.drawson" })).await;
    // A step that fails tells its own error, not changes nobody made.
    let refused = f
        .refused("drawson_run", json!({ "path": "a.drawson", "basis": created["revision"], "steps": [{ "command": "no.such", "params": {} }] }))
        .await;
    assert!(refused.get("others").is_none(), "{refused}");
    let read = f.ok("drawson_inspect", json!({ "path": "a.drawson" })).await;
    assert_eq!(read["revision"], created["revision"], "nobody changed the file since it was made: {read}");
    let ran = f.ok("drawson_run", json!({ "path": "a.drawson", "basis": created["revision"], "steps": [append("hello")] })).await;
    assert!(ran.get("others").is_none(), "{ran}");

    // What it draws on is watched from the start: a change of that is still told.
    std::fs::write(&library, "beta").unwrap_or_else(|err| panic!("{err}"));
    let after = f.ok("drawson_inspect", json!({ "path": "a.drawson" })).await;
    assert_ne!(after["revision"], ran["revision"], "{after}");
    f.shutdown().await;
}

// ---- `<prefix>_commands`: several searches in one ----

/// regressions/issue-commands-one-at-a-time
#[tokio::test]
async fn one_query_asks_for_several_commands() {
    let Some(f) = Fixture::new("asks", "", &[("a.asks", "hello")]) else { return };
    let ids = |answer: &Value| -> Vec<String> {
        answer["commands"].as_array().into_iter().flatten().filter_map(|command| command["id"].as_str().map(str::to_owned)).collect()
    };
    // Ids: each in full, in the order asked, and nothing else.
    let named = f.ok("asks_commands", json!({ "path": "a.asks", "query": "text.clear, text.append" })).await;
    let spaced = f.ok("asks_commands", json!({ "path": "a.asks", "query": "text.clear text.append" })).await;
    assert_eq!(ids(&named), ["text.clear", "text.append"], "{named}");
    assert_eq!(named["commands"], spaced["commands"]);
    assert!(named["commands"][1]["params"]["properties"]["text"].is_object(), "in full: {named}");
    // An id the kit does not have finds its nearest; the others are still there.
    let mixed = f.ok("asks_commands", json!({ "path": "a.asks", "query": "text.append text.nosuch" })).await;
    assert_eq!(ids(&mixed)[0], "text.append", "{mixed}");
    assert!(ids(&mixed).len() > 1, "{mixed}");
    // A file not made yet: the kit's commands all the same.
    let before = f.ok("asks_commands", json!({ "path": "later.asks", "query": "text.append" })).await;
    assert_eq!(ids(&before), ["text.append"], "{before}");
    assert!(!f.file("later.asks").exists());
    f.shutdown().await;
}

// ---- `<prefix>_create` and the folders of its path ----

#[tokio::test]
async fn create_makes_the_missing_folders_of_its_path() {
    let Some(f) = Fixture::new("folders", "", &[]) else { return };
    let created = f.ok("folders_create", json!({ "path": "mail/2026/inbox.folders" })).await;
    assert_eq!(created["files"][0]["path"], "mail/2026/inbox.folders", "{created}");
    assert!(f.file("mail/2026/inbox.folders").is_file(), "the file is written in the folders made for it");
    let bytes = std::fs::read(f.file("mail/2026/inbox.folders")).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(created["files"][0]["version"], hex::encode(<sha2::Sha256 as sha2::Digest>::digest(bytes)), "its version (KHP A30): {created}");

    // A folder that is a file, or a hidden folder, is still refused, and nothing is made.
    std::fs::write(f.file("plain"), "a file").unwrap_or_else(|err| panic!("{err}"));
    let refused = f.refused("folders_create", json!({ "path": "plain/x.folders" })).await;
    assert_eq!(refused["error"]["code"], "invalid-params", "{refused}");
    let hidden = f.refused("folders_create", json!({ "path": "a/.hidden/x.folders" })).await;
    assert!(hidden["error"]["message"].as_str().unwrap_or_default().contains("hidden"), "{hidden}");
    assert!(!f.file("a").exists(), "a refused create makes no folder");
    f.shutdown().await;
}

#[tokio::test]
async fn create_never_makes_folders_through_a_link_out_of_the_workspace() {
    let Some(f) = Fixture::new("linked", "", &[]) else { return };
    let outside = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::os::unix::fs::symlink(outside.path(), f.file("out")).unwrap_or_else(|err| panic!("{err}"));
    let refused = f.refused("linked_create", json!({ "path": "out/new/x.linked" })).await;
    assert_eq!(refused["error"]["code"], "not-allowed", "{refused}");
    assert!(!outside.path().join("new").exists(), "no folder is made outside the workspace");
    f.shutdown().await;
}

// ---- A host's system write (`origin: "system"`) ----

fn system(label: &str) -> tools::CallOptions {
    tools::CallOptions { system: tools::SystemOrigin::new(label), ..tools::CallOptions::default() }
}

#[tokio::test]
async fn system_a_hosts_run_writes_as_the_app_and_is_not_refused_after_a_change_outside() {
    let Some(f) = Fixture::new("hostrun", "", &[("a.hostrun", "hello")]) else { return };
    let path = "a.hostrun";
    let ran = f.ok_with("hostrun_run", json!({ "path": path, "steps": [append(" synced")] }), system("emailsync")).await;
    assert_eq!(ran["saved"], true, "{ran}");
    assert_eq!(f.read(path), "hello synced");

    // A change made outside is told, not refused: the host's steps carry no ids it read before.
    let theirs = "someone else's text";
    f.write_outside(path, theirs, earlier(&f, path));
    let again = f.ok_with("hostrun_run", json!({ "path": path, "steps": [append(" again")] }), system("emailsync")).await;
    assert_eq!(again["changedOutside"]["path"], path, "{again}");
    assert_eq!(f.read(path), format!("{theirs} again"));
    f.shutdown().await;
}

/// regressions/issue-host-call-takes-agents-notice
#[tokio::test]
async fn system_a_hosts_call_leaves_the_agent_its_refusal_after_a_change_outside() {
    let Some(f) = Fixture::new("hostleaves", "", &[("a.hostleaves", "hello")]) else { return };
    let path = "a.hostleaves";
    f.ok("hostleaves_run", json!({ "path": path, "steps": [append(" mine")] })).await;
    f.ok_with("hostleaves_inspect", json!({ "path": path }), system("emailsync")).await;

    // The host reads and writes between the change and the agent's next write, as a desktop app does.
    let theirs = "someone else's text";
    f.write_outside(path, theirs, earlier(&f, path));
    let told = f.ok_with("hostleaves_inspect", json!({ "path": path }), system("emailsync")).await;
    assert_eq!(told["changedOutside"]["path"], path, "the host is told too: {told}");
    let ran = f.ok_with("hostleaves_run", json!({ "path": path, "steps": [append(" synced")] }), system("emailsync")).await;
    assert!(ran.get("changedOutside").is_none(), "the host is told once: {ran}");

    let refused = f.refused("hostleaves_run", json!({ "path": path, "steps": [append(" again")] })).await;
    assert_eq!(refused["changedOutside"]["path"], path, "{refused}");
    assert_eq!(f.read(path), format!("{theirs} synced"), "the refused run changed nothing");
    f.ok("hostleaves_run", json!({ "path": path, "steps": [append(" again")] })).await;
    assert_eq!(f.read(path), format!("{theirs} synced again"));
    f.shutdown().await;
}

/// regressions/issue-host-call-takes-agents-notice
#[tokio::test]
async fn system_a_caller_that_never_called_on_a_file_is_not_told_of_a_change_only_the_other_saw() {
    let Some(f) = Fixture::new("hostonly", "", &[("a.hostonly", "hello"), ("b.hostonly", "hello")]) else { return };
    let path = "a.hostonly";
    f.ok_with("hostonly_inspect", json!({ "path": path }), system("emailsync")).await;
    f.write_outside(path, "someone else's text", earlier(&f, path));
    f.ok_with("hostonly_inspect", json!({ "path": path }), system("emailsync")).await;
    let first = f.ok("hostonly_run", json!({ "path": path, "steps": [append("!")] })).await;
    assert!(first.get("changedOutside").is_none(), "the agent remembers nothing of the file: {first}");

    let path = "b.hostonly";
    f.ok("hostonly_inspect", json!({ "path": path })).await;
    f.write_outside(path, "someone else's text", earlier(&f, path));
    let first = f.ok_with("hostonly_inspect", json!({ "path": path }), system("emailsync")).await;
    assert!(first.get("changedOutside").is_none(), "nor does the host: {first}");
    let agent = f.ok("hostonly_inspect", json!({ "path": path })).await;
    assert_eq!(agent["changedOutside"]["path"], path, "the agent is told: {agent}");
    f.shutdown().await;
}

// ---- Whose `canUndo` ----

/// regressions/issue-can-undo-is-the-callers
#[tokio::test]
async fn can_undo_says_whether_the_callers_own_edit_undo_takes_a_step_back() {
    let Some(f) = Fixture::new("canundo", "", &[("a.canundo", "hello")]) else { return };
    let path = "a.canundo";
    let as_agent = |agent: &'static str, tool: &'static str, input: Value| {
        let kits = &f.kits;
        async move {
            let answer = tools::call_as(kits, tool, &input, tools::CallOptions::default(), agent).await;
            answer.and_then(Result::ok).unwrap_or_else(|| panic!("{tool} by {agent}")).output
        }
    };
    let can = |document: &Value| (document["canUndo"].clone(), document["canRedo"].clone());
    let (yes, no) = (json!(true), json!(false));

    let read = as_agent("ada", "canundo_inspect", json!({ "path": path })).await;
    assert_eq!(can(&read), (no.clone(), no.clone()), "nothing was done yet: {read}");
    let ran = as_agent("ada", "canundo_run", json!({ "path": path, "steps": [append(" one")] })).await;
    assert_eq!(can(&ran["document"]), (yes.clone(), no.clone()), "{ran}");
    let read = as_agent("ada", "canundo_inspect", json!({ "path": path })).await;
    assert_eq!(can(&read), (yes.clone(), no.clone()), "{read}");
    // An undo by another agent would take back ada's step, so it is refused: `canUndo` is false.
    let read = as_agent("bob", "canundo_inspect", json!({ "path": path })).await;
    assert_eq!(can(&read), (no.clone(), no.clone()), "{read}");
    // Nor does a host's system call undo anything.
    let read = f.ok_with("canundo_inspect", json!({ "path": path }), system("emailsync")).await;
    assert_eq!(can(&read), (no.clone(), no.clone()), "{read}");

    let undone = as_agent("ada", "canundo_run", json!({ "path": path, "steps": [{ "command": "edit.undo" }] })).await;
    assert_eq!(can(&undone["document"]), (no, yes), "{undone}");
    assert_eq!(f.read(path), "hello");
    f.shutdown().await;
}

#[tokio::test]
async fn system_a_hosts_write_neither_undoes_nor_batches() {
    let Some(f) = Fixture::new("hostno", "", &[("a.hostno", "hello")]) else { return };
    let path = "a.hostno";
    let undo = json!({ "path": path, "steps": [{ "command": "edit.undo" }] });
    match tools::call_with(&f.kits, "hostno_run", &undo, system("emailsync")).await {
        Some(Err(error)) => assert_eq!(error.structured()["error"]["code"], "invalid-params"),
        other => panic!("an undo step in a system write is refused: {other:?}"),
    }
    let batch = json!({ "path": path, "ops": [{ "op": "set", "target": "root", "field": "text", "value": "x" }] });
    match tools::call_with(&f.kits, "hostno_batch", &batch, system("emailsync")).await {
        Some(Err(error)) => assert_eq!(error.structured()["error"]["code"], "unsupported"),
        other => panic!("a system batch is refused: {other:?}"),
    }
    assert_eq!(f.read(path), "hello", "nothing ran");
    f.shutdown().await;
}

/// A command that reads a file takes its workspace path in a document of any folder. A path from
/// the document's folder names nothing, one through `..` is refused, in a batch too, and an error
/// names the file as the agent did.
#[tokio::test]
async fn files_are_named_by_their_workspace_path_whatever_the_documents_folder() {
    let Some(f) = Fixture::new("lentfile", "KITION_KIT_MOCK_TEXT_FILE=1", &[]) else { return };
    for (file, text) in
        [("a.lentfile", ""), ("docs/b.lentfile", ""), ("docs/2026/c.lentfile", ""), ("parts/one.txt", " one"), ("docs/two.txt", " two")]
    {
        std::fs::create_dir_all(f.file(file).parent().unwrap_or(f.workspace.path())).unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(f.file(file), text).unwrap_or_else(|err| panic!("{err}"));
    }
    let from = |file: &str| json!({ "command": "text.appendFile", "params": { "path": file } });
    for path in ["a.lentfile", "docs/b.lentfile", "docs/2026/c.lentfile"] {
        let ran = f.ok("lentfile_run", json!({ "path": path, "steps": [from("parts/one.txt"), from("docs/two.txt")] })).await;
        assert_eq!(f.read(path), " one two", "{ran}");
        let again = json!({ "path": path, "basis": ran["revision"], "steps": [append("!"), from("parts/one.txt")] });
        f.ok("lentfile_run", again).await;
        assert_eq!(f.read(path), " one two! one", "a run with a basis");

        let missing = f.refused("lentfile_run", json!({ "path": path, "steps": [from("parts/none.txt")] })).await;
        let said = missing["error"]["message"].as_str().unwrap_or_default();
        assert!(said.contains("parts/none.txt") && !said.contains("../"), "{said}");
        f.refused("lentfile_run", json!({ "path": path, "steps": [from("two.txt")] })).await;
        let refused = f.refused("lentfile_run", json!({ "path": path, "steps": [from("../parts/one.txt")] })).await;
        assert_eq!(refused["error"]["code"], "not-allowed", "{refused}");
        let op = json!({ "op": "command", "id": "text.appendFile", "params": { "path": "../parts/one.txt" } });
        let refused = f.refused("lentfile_batch", json!({ "path": path, "ops": [op] })).await;
        assert_eq!(refused["error"]["code"], "not-allowed", "{refused}");
        assert_eq!(f.read(path), " one two! one", "nothing of a refused call stays");
    }
    f.shutdown().await;
}

// ---- The file as it was before Kition (document-data standard, D20) ----

#[tokio::test]
async fn the_file_an_agent_first_saves_over_is_kept() {
    let Some(f) = Fixture::new("original", "", &[("a.original", "hello")]) else { return };
    let path = "a.original";
    f.ok("original_run", json!({ "path": path, "steps": [append(" one")] })).await;
    f.ok("original_run", json!({ "path": path, "steps": [append(" two")] })).await;
    assert_eq!(f.read(path), "hello one two");

    let root = f.workspace.path().canonicalize().unwrap_or_else(|err| panic!("{err}"));
    let store = kition_document_store::DocumentStore::new(&root);
    let originals = store.originals(path).unwrap_or_else(|err| panic!("{err}"));
    let kept = originals.list().unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(kept.len(), 1, "one file, as it was before the first save: {kept:?}");
    originals.copy_to(&kept[0].sha256, &root.join("copy.original")).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(f.read("copy.original"), "hello");
    f.shutdown().await;
}

// ---- A kit that stops between a run's steps and its save ----

#[tokio::test]
async fn a_run_whose_kit_stopped_before_the_save_does_not_say_saved() {
    let Some(f) = Fixture::new("stops", "KITION_KIT_MOCK_PARTS=slides KITION_KIT_MOCK_CONTEXT=stop-restore", &[("a.stops", "hello")]) else {
        return;
    };
    let path = "a.stops";
    let failed = f.refused("stops_run", json!({ "path": path, "steps": [append(" one")] })).await;
    assert_eq!(failed["saved"], false, "{failed}");
    assert_eq!(failed["completed"], json!([]), "{failed}");
    assert_eq!(commands(&failed["rolledBack"]), ["text.append"], "the step went with the process: {failed}");
    assert_eq!(f.read(path), "hello");
    // With `save: false` the steps are gone as well, and the answer says so.
    let failed = f.refused("stops_run", json!({ "path": path, "steps": [append(" one")], "save": false })).await;
    assert_eq!(commands(&failed["rolledBack"]), ["text.append"], "{failed}");
    f.shutdown().await;
}
