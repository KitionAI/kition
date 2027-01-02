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
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use kition_kit_process_protocol::types::Origin;
use kition_kits::tools;
use kition_kits::{Caller, KitDefinition, KitManager};
use serde_json::{Map, Value, json};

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
        Self::of(kit(name), name, env, files)
    }

    /// [`Fixture::new`] for `kit`, whose manifest the test wrote.
    fn of(kit: &'static KitDefinition, name: &str, env: &str, files: &[(&str, &str)]) -> Option<Self> {
        let mock = mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
        let bin = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        for (file, text) in files {
            std::fs::write(workspace.path().join(file), text).unwrap_or_else(|err| panic!("{err}"));
        }
        let kits = KitManager::new(Some(workspace.path().to_path_buf()), vec![(kit, Some(as_kit(bin.path(), &mock, name, env)))]);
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

// ---- A1: a run takes at most 50 steps ----

/// regressions/issue-run-step-limit: 51 steps are refused with nothing run, 50 run.
#[tokio::test]
async fn a_run_takes_the_steps_its_schema_says_and_no_more() {
    let Some(f) = Fixture::new("fiftysteps", "", &[("a.fiftysteps", "hello")]) else { return };
    let run = |count: usize| json!({ "path": "a.fiftysteps", "steps": (0..count).map(|_| append("x")).collect::<Vec<_>>() });
    let refused = f.refused("fiftysteps_run", run(51)).await;
    assert_eq!(refused["error"]["code"], "invalid-params", "{refused}");
    assert!(refused["error"]["message"].as_str().is_some_and(|said| said.contains("51 steps") && said.contains("at most 50")), "{refused}");
    assert_eq!(f.read("a.fiftysteps"), "hello", "nothing was run");
    let ran = f.ok("fiftysteps_run", run(50)).await;
    assert_eq!(ran["completed"].as_array().map(Vec::len), Some(50), "{ran}");
    assert_eq!(f.read("a.fiftysteps"), format!("hello{}", "x".repeat(50)));
    f.shutdown().await;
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

/// regressions/issue-template-target-extension
///
/// A source that makes another format than `path` names is refused in the call's own words: `path` as
/// it was given, not the next free name the kit was to write, and what to give instead. Where no
/// `path` would do, because the tool makes no file of that format, it says so.
#[tokio::test]
async fn create_says_which_path_or_template_makes_the_file_asked_for() {
    let kit = |name: &str, creates: &[&str]| {
        let creates: Vec<Value> = creates.iter().map(|extension| json!({ "id": format!("mock.{extension}"), "extension": extension })).collect();
        let manifest = json!({
            "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
            "formats": [
                { "id": name, "extensions": [name], "role": "edit" },
                { "id": "mock.template", "extensions": ["mocktpl"], "role": "view", "instantiatesAs": name },
                { "id": "mock.view", "extensions": ["mockview"], "role": "view" }
            ],
            "creates": creates,
            "agent": { "prefix": name, "tools": "document" },
            "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
        });
        KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
    };
    for (name, creates, said) in [
        (
            "onlydoc",
            vec!["onlydoc"],
            "`path` is \"out/letter.onlydoc\": a new document made from \"page.mockview\" is a .mockview file, which onlydoc_create does not make. For a .onlydoc file, give `from` one of these: .onlydoc, .mocktpl. Nothing was created.",
        ),
        (
            "bothdoc",
            vec!["bothdoc", "mockview"],
            "`path` is \"out/letter.bothdoc\": a new document made from \"page.mockview\" is a .mockview file. Give a `path` that ends in .mockview. For a .bothdoc file, give `from` one of these: .bothdoc, .mocktpl. Nothing was created.",
        ),
    ] {
        let files = [("page.mockview", "Words"), ("lease.mocktpl", "Terms"), ("notes.txt", "not the kit's")];
        let Some(f) = Fixture::of(kit(name, &creates), name, "KITION_KIT_MOCK_TEMPLATES=1", &files) else { return };
        let (create, path) = (format!("{name}_create"), format!("out/letter.{name}"));
        f.ok(&create, json!({ "path": path, "from": "lease.mocktpl" })).await;
        let refused = f.refused(&create, json!({ "path": path, "from": "page.mockview" })).await;
        assert_eq!(refused["error"]["code"], "unsupported", "{refused}");
        assert_eq!(refused["error"]["message"], said);
        assert!(!f.file(&format!("out/letter 2.{name}")).exists(), "nothing was written");

        let refused = f.refused(&create, json!({ "path": path, "from": "notes.txt" })).await;
        let message = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(
            message.starts_with("`from` is \"notes.txt\": ") && message.contains(&format!(".{name}, .mocktpl. Nothing was created.")),
            "{message}"
        );
        f.shutdown().await;
    }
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

// ---- `<prefix>_check`: the first of each kind ----

/// regressions/issue-check-lists-every-old-fault
#[tokio::test]
async fn a_check_lists_the_first_of_each_code_and_one_code_whole_when_asked() {
    let Some(f) = Fixture::new("faults", "KITION_KIT_MOCK_FAULTS=132", &[("a.faults", "TODO")]) else { return };
    let path = "a.faults";
    let checked = tools::call(&f.kits, "faults_check", &json!({ "path": path })).await.and_then(Result::ok).expect("the check answers");
    let codes = |answer: &Value| -> Vec<String> {
        answer["diagnostics"].as_array().into_iter().flatten().filter_map(|found| found["code"].as_str().map(str::to_owned)).collect()
    };
    let listed = codes(&checked.output);
    assert_eq!((listed.len(), listed[0].as_str()), (11, "mock.todo"), "{}", checked.output);
    assert_eq!(checked.output["truncated"], json!({ "mock.fault": 122 }));
    assert!(checked.summary.contains("1 warning, 132 notes") && checked.summary.contains("`code`"), "{}", checked.summary);
    assert!(checked.summary.chars().count() + checked.output.to_string().chars().count() <= 6_000);

    // Named, a code is read to its end.
    let mut read = 0;
    let mut cursor = None;
    loop {
        let page = f.ok("faults_check", json!({ "path": path, "code": "mock.fault", "cursor": cursor })).await;
        assert_eq!(page["total"], 132, "{page}");
        assert!(page.to_string().chars().count() <= 6_000, "{page}");
        for found in page["diagnostics"].as_array().into_iter().flatten() {
            read += 1;
            assert_eq!(found["target"]["objectId"], format!("picture:{read}"));
        }
        let Some(next) = page["next"].as_str() else { break };
        cursor = Some(next.to_owned());
    }
    assert_eq!(read, 132);
    let none = tools::call(&f.kits, "faults_check", &json!({ "path": path, "code": "mock.other" })).await.and_then(Result::ok).expect("answers");
    assert_eq!((&none.output["diagnostics"], &none.output["total"]), (&json!([]), &json!(0)));
    assert!(none.summary.contains("`mock.fault` (132)"), "{}", none.summary);
    let refused = f.refused("faults_check", json!({ "path": path, "cursor": "10" })).await;
    assert_eq!(refused["error"]["code"], "invalid-params", "{refused}");

    // What a scorer compares is the kit's whole list, by the environment's call and `documents.check`.
    let whole = tools::call_as_environment(&f.kits, "faults_check", &json!({ "path": path }), tools::CallOptions::default(), "env").await;
    let whole = whole.and_then(Result::ok).expect("answers").output;
    assert_eq!((codes(&whole).len(), whole.get("truncated")), (133, None));
    let view = f.kits.open(Caller::User, path).await.expect("opens");
    let kits = f.kits.check(Caller::User, view.kit_id, &view.document_id).await.expect("checks").expect("answers");
    assert_eq!(codes(&kits).len(), 133);
    f.shutdown().await;
}

/// Many codes whose messages are long: the answer as an agent is sent it keeps to its size, names every
/// code, and each is read whole when it is named.
/// regressions/issue-check-lists-every-old-fault
#[tokio::test]
async fn a_check_of_many_codes_with_long_messages_keeps_to_its_size_and_names_each() {
    for (kit, codes, of_each) in [("manycodes", 30, 2), ("morecodes", 120, 1)] {
        let env = format!("KITION_KIT_MOCK_FAULTS={} KITION_KIT_MOCK_FAULT_CODES={codes}", codes * of_each);
        let path = format!("a.{kit}");
        let Some(f) = Fixture::new(kit, &env, &[(&path, "hello")]) else { return };
        let sent = async |arguments: Value| {
            let request =
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": format!("{kit}_check"), "arguments": arguments } });
            let answer = kition_kits::mcp::handle(&f.kits, &request).await.expect("a request is answered")["result"].clone();
            (answer["content"][0]["text"].as_str().unwrap_or_default().to_owned(), answer["structuredContent"].clone())
        };
        let (text, checked) = sent(json!({ "path": path })).await;
        assert!(text.chars().count() <= 6_000, "{} characters: {text}", text.chars().count());
        let mut named: std::collections::BTreeSet<&str> =
            checked["truncated"].as_object().into_iter().flatten().map(|(code, _)| code.as_str()).collect();
        let listed = checked["diagnostics"].as_array().expect("a list");
        assert!(!listed.is_empty(), "{checked}");
        named.extend(listed.iter().filter_map(|found| found["code"].as_str()));
        assert_eq!(named.len(), codes, "every code is there: {checked}");
        assert!(listed.iter().all(|found| found["message"].as_str().is_some_and(|message| message.ends_with('\u{2026}'))), "{checked}");
        assert!(text.contains("shortened"), "and the summary says so: {text}");

        let (text, one) = sent(json!({ "path": path, "code": "mock.fault-7" })).await;
        assert_eq!(one["total"], of_each, "{one}");
        assert!(one["diagnostics"][0]["message"].as_str().is_some_and(|message| message.chars().count() > 1_000), "whole: {one}");
        assert!(text.chars().count() <= 6_000);
        f.shutdown().await;
    }
}

/// The check of `arguments` as an agent is sent it: its text, no longer than it may be, and its output.
async fn sent_check(f: &Fixture, kit: &str, arguments: Value) -> (String, Value) {
    // The tests of this file are one connection, which has one request of an id in flight.
    static NEXT: AtomicU64 = AtomicU64::new(1_000);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let request = json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": format!("{kit}_check"), "arguments": arguments } });
    let answer = kition_kits::mcp::handle(&f.kits, &request).await.expect("a request is answered")["result"].clone();
    assert_eq!(answer["isError"], false, "{answer}");
    let text = answer["content"][0]["text"].as_str().unwrap_or_default().to_owned();
    assert!(text.chars().count() <= 6_000, "{} characters: {text}", text.chars().count());
    (text, answer["structuredContent"].clone())
}

/// The codes `checked` names, listed or counted.
fn named_codes(checked: &Value) -> std::collections::BTreeSet<String> {
    let listed = checked["diagnostics"].as_array().into_iter().flatten().filter_map(|found| found["code"].as_str());
    listed.chain(checked["truncated"].as_object().into_iter().flatten().map(|(code, _)| code.as_str())).map(str::to_owned).collect()
}

/// More codes than an answer can name are named a page at a time, each on one page; a code nobody found
/// is answered as shortly.
/// regressions/issue-check-lists-every-old-fault
#[tokio::test]
async fn a_check_of_more_codes_than_an_answer_names_is_read_page_by_page() {
    let env = "KITION_KIT_MOCK_FAULTS=1000 KITION_KIT_MOCK_FAULT_CODES=500";
    let Some(f) = Fixture::new("pagedcodes", env, &[("a.pagedcodes", "hello")]) else { return };
    let mut named = std::collections::BTreeSet::new();
    let (mut cursor, mut pages) = (Value::Null, 0);
    loop {
        let (text, page) = sent_check(&f, "pagedcodes", json!({ "path": "a.pagedcodes", "cursor": cursor })).await;
        assert!(page["diagnostics"].as_array().is_some_and(|listed| !listed.is_empty()), "{page}");
        let here = named_codes(&page);
        assert!(!here.is_empty() && here.is_disjoint(&named), "each code is on one page: {page}");
        named.extend(here);
        pages += 1;
        cursor = page["next"].clone();
        if cursor.is_null() {
            break;
        }
        assert!(text.contains(&format!("`cursor: {cursor}`")), "{text}");
    }
    assert_eq!(named.len(), 500);
    assert!(pages > 1);

    let (text, none) = sent_check(&f, "pagedcodes", json!({ "path": "a.pagedcodes", "code": "mock.other".repeat(1_000) })).await;
    assert_eq!((&none["diagnostics"], &none["total"]), (&json!([]), &json!(0)));
    assert!(text.contains("`mock.fault-1` (2)") && text.contains("more codes"), "{text}");
    f.shutdown().await;
}

/// A diagnostic that is longer than an answer is shortened with the others, and read in parts, whole,
/// when its code is named.
/// regressions/issue-check-lists-every-old-fault
#[tokio::test]
async fn a_diagnostic_longer_than_an_answer_is_read_in_parts() {
    let env = "KITION_KIT_MOCK_FAULTS=2 KITION_KIT_MOCK_FAULT_CODES=1 KITION_KIT_MOCK_FAULT_WORDS=1500";
    let Some(f) = Fixture::new("longfault", env, &[("a.longfault", "hello")]) else { return };
    let (_, checked) = sent_check(&f, "longfault", json!({ "path": "a.longfault" })).await;
    assert_eq!((checked["diagnostics"].as_array().map(Vec::len), &checked["truncated"]), (Some(1), &json!({ "mock.fault-1": 1 })), "{checked}");
    let (mut parts, mut whole, mut cursor) = (String::new(), Vec::new(), Value::Null);
    loop {
        let (_, page) = sent_check(&f, "longfault", json!({ "path": "a.longfault", "code": "mock.fault-1", "cursor": cursor })).await;
        assert_eq!(page["total"], 2, "{page}");
        parts.push_str(page["part"].as_str().unwrap_or_else(|| panic!("a part: {page}")));
        cursor = page["next"].clone();
        if cursor.as_str().is_none_or(|next| !next.contains('.')) {
            whole.push(serde_json::from_str::<Value>(&parts).unwrap_or_else(|err| panic!("{err}: {parts}")));
            parts.clear();
        }
        if cursor.is_null() {
            break;
        }
    }
    let view = f.kits.open(Caller::User, "a.longfault").await.expect("opens");
    let mut kits = f.kits.check(Caller::User, view.kit_id, &view.document_id).await.expect("checks").expect("answers")["diagnostics"].clone();
    for found in kits.as_array_mut().expect("a list") {
        assert!(found["target"]["time"].is_i64(), "{found}");
        found["target"]["time"] = json!(1.5);
    }
    assert_eq!(json!(whole), kits, "both are read as the kit found them, their times in seconds");
    f.shutdown().await;
}

/// What the call adds, the changes of others since `basis`, is in the same size: when they are long they
/// are counted, and the next call with the `basis` lists them.
/// regressions/issue-check-lists-every-old-fault
#[tokio::test]
async fn a_check_that_tells_what_others_changed_keeps_to_its_size() {
    let env = "KITION_KIT_MOCK_ORDER=matrix KITION_KIT_MOCK_FAULTS=120 KITION_KIT_MOCK_FAULT_CODES=120";
    let path = "a.checkothers";
    let items = |name: &str| -> Value {
        let item = |at: usize| json!({ "key": format!("item-{at}"), "name": format!("{name} {at}"), "data": {}, "extra": 0 });
        json!({ "items": (0..60).map(item).collect::<Vec<_>>(), "other": [] })
    };
    let Some(f) = Fixture::new("checkothers", env, &[(path, &items("Before").to_string())]) else { return };
    let basis = f.ok("checkothers_inspect", json!({ "path": path })).await["revision"].clone();
    f.write_outside(path, &items(&"After ".repeat(40)).to_string(), earlier(&f, path));
    let (_, checked) = sent_check(&f, "checkothers", json!({ "path": path, "basis": basis })).await;
    assert_eq!(checked["others"]["truncated"]["changed"], 60, "{checked}");
    assert_eq!(checked["others"]["by"], json!(["outside"]), "{checked}");
    assert_eq!(named_codes(&checked).iter().filter(|code| code.starts_with("mock.fault-")).count(), 120, "{checked}");
    let told = f.ok("checkothers_inspect", json!({ "path": path, "basis": basis })).await;
    assert_eq!(told["others"]["changed"].as_array().map(Vec::len), Some(50), "{told}");
    f.shutdown().await;
}

// ---- One version of a document is read whole once ----

/// regressions/issue-run-reads-document-three-times
#[tokio::test]
async fn a_document_is_read_whole_once_a_version() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let requests = dir.path().join("requests");
    let env = format!("KITION_KIT_MOCK_REQUESTS='{}'", requests.display());
    let Some(f) = Fixture::new("readonce", &env, &[("a.readonce", "hello")]) else { return };
    let path = "a.readonce";
    // How often every object was listed since the last count.
    let whole = || {
        let asked = std::fs::read_to_string(&requests).unwrap_or_default();
        std::fs::write(&requests, "").unwrap_or_else(|err| panic!("{err}"));
        asked.lines().filter(|line| *line == "model.batch objects").count()
    };

    let first = f.ok("readonce_inspect", json!({ "path": path })).await;
    assert_eq!(whole(), 1, "a file read for the first time");
    f.ok("readonce_inspect", json!({ "path": path })).await;
    f.ok("readonce_check", json!({ "path": path })).await;
    f.ok("readonce_commands", json!({ "path": path, "query": "text" })).await;
    assert_eq!(whole(), 0, "calls that only read read nothing again");
    for text in [" one", " two", " three"] {
        f.ok("readonce_run", json!({ "path": path, "steps": [append(text)] })).await;
        assert_eq!(whole(), 1, "a write reads the version it made, once");
    }

    // The file read again is another document: what others did in it is found.
    f.write_outside(path, "someone else's text", earlier(&f, path));
    let told = f.ok("readonce_inspect", json!({ "path": path, "basis": first["revision"] })).await;
    assert_eq!(told["details"]["text"], "someone else's text", "{told}");
    assert_eq!(told["others"]["unnamed"], json!({ "Note": { "changed": 1 } }), "{told}");
    assert_eq!(whole(), 1, "a file read again from the disk is read whole again");
    f.shutdown().await;
}

/// A document read again, or opened again in another process under the same id, is read whole again,
/// also when its version is the one it had.
#[tokio::test]
async fn a_document_read_or_opened_again_at_its_version_is_read_whole_again() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let requests = dir.path().join("requests");
    let env = format!("KITION_KIT_MOCK_REQUESTS='{}' KITION_KIT_MOCK_SAME_VERSION=1", requests.display());
    let Some(f) = Fixture::new("readagain", &env, &[("a.readagain", "hello")]) else { return };
    let path = "a.readagain";
    let inspected = |asked: &str| {
        let whole = asked.lines().filter(|line| *line == "model.batch objects").count();
        std::fs::write(&requests, "").unwrap_or_else(|err| panic!("{err}"));
        whole
    };
    let read = || std::fs::read_to_string(&requests).unwrap_or_default();

    f.ok("readagain_inspect", json!({ "path": path })).await;
    assert_eq!(inspected(&read()), 1);
    f.ok("readagain_inspect", json!({ "path": path })).await;
    assert_eq!(inspected(&read()), 0, "nothing happened to it");
    let view = f.kits.open(Caller::User, path).await.expect("opens");
    f.kits.reload(view.kit_id, &view.document_id).await.expect("reads its file again");
    f.ok("readagain_inspect", json!({ "path": path })).await;
    assert_eq!(inspected(&read()), 1, "read again from its file");
    f.kits.close_file(path).await;
    f.ok("readagain_inspect", json!({ "path": path })).await;
    assert_eq!(inspected(&read()), 1, "opened again");
    let opened = f.kits.open(Caller::User, path).await.expect("opens");
    assert_eq!(opened.document_id, view.document_id, "the host's id is kept");
    f.shutdown().await;
}

/// A read whose derived values the kit could not say is not kept: the next one asks again.
#[tokio::test]
async fn a_read_without_its_derived_values_is_not_kept() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let (requests, fails) = (dir.path().join("requests"), dir.path().join("fails"));
    let env = format!(
        "KITION_KIT_MOCK_ORDER=matrix KITION_KIT_MOCK_DERIVED=1 KITION_KIT_MOCK_REQUESTS='{}' KITION_KIT_MOCK_FAILS_AT='{}'",
        requests.display(),
        fails.display()
    );
    let file = json!({ "items": [{ "key": "A", "name": "Anchor", "data": {}, "extra": 0 }], "other": [] }).to_string();
    let Some(f) = Fixture::new("readfacts", &env, &[("a.readfacts", &file)]) else { return };
    let path = "a.readfacts";
    let whole = || {
        let asked = std::fs::read_to_string(&requests).unwrap_or_default();
        std::fs::write(&requests, "").unwrap_or_else(|err| panic!("{err}"));
        asked.lines().filter(|line| *line == "model.batch objects").count()
    };
    std::fs::write(&fails, "model.derived 0").unwrap_or_else(|err| panic!("{err}"));
    f.ok("readfacts_inspect", json!({ "path": path })).await;
    assert!(!fails.exists(), "the kit was asked for the derived values");
    assert_eq!(whole(), 2, "the first read had none of them, so the document was read once more");
    f.ok("readfacts_inspect", json!({ "path": path })).await;
    assert_eq!(whole(), 0, "the second was whole");
    f.shutdown().await;
}

/// Nor is one whose derived values leave an object out, however often: the read after it is whole.
#[tokio::test]
async fn a_read_whose_derived_values_leave_an_object_out_is_not_kept() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let (requests, gaps) = (dir.path().join("requests"), dir.path().join("gaps"));
    let env = format!(
        "KITION_KIT_MOCK_ORDER=matrix KITION_KIT_MOCK_DERIVED=1 KITION_KIT_MOCK_REQUESTS='{}' KITION_KIT_MOCK_DERIVED_GAPS='{}'",
        requests.display(),
        gaps.display()
    );
    let file = json!({ "items": [{ "key": "A", "name": "Anchor", "data": {}, "extra": 0 }], "other": [] }).to_string();
    let Some(f) = Fixture::new("readgaps", &env, &[("a.readgaps", &file)]) else { return };
    let whole = || {
        let asked = std::fs::read_to_string(&requests).unwrap_or_default();
        std::fs::write(&requests, "").unwrap_or_else(|err| panic!("{err}"));
        asked.lines().filter(|line| *line == "model.batch objects").count()
    };
    std::fs::write(&gaps, "leave out").unwrap_or_else(|err| panic!("{err}"));
    for _ in 0..2 {
        f.ok("readgaps_inspect", json!({ "path": "a.readgaps" })).await;
        assert!(whole() > 0, "asked again as long as they are not all there");
    }
    std::fs::remove_file(&gaps).unwrap_or_else(|err| panic!("{err}"));
    f.ok("readgaps_inspect", json!({ "path": "a.readgaps" })).await;
    assert_eq!(whole(), 1, "read whole, and kept");
    f.ok("readgaps_inspect", json!({ "path": "a.readgaps" })).await;
    assert_eq!(whole(), 0);
    f.shutdown().await;
}

/// The kit reads a file that changed again when a person opens it, or when the server tells it of the
/// change, and may answer the version it had. The agent's next call still finds the change; and when
/// what the agent saw before it is no longer known, a stale write is refused, never let through as if
/// nothing had changed.
#[tokio::test]
async fn a_change_read_at_the_same_version_before_the_agents_next_call_is_found() {
    for notified in [false, true] {
        for known in [true, false] {
            let path = "a.sameversion";
            let Some(mut f) = Fixture::new("sameversion", "KITION_KIT_MOCK_SAME_VERSION=1", &[(path, "hello")]) else { return };
            if !known {
                // No history is kept: what the document held before is not known after the reread.
                f.kits = f.kits.with_history_blob_limit(1);
            }
            let seen = f.ok("sameversion_inspect", json!({ "path": path })).await;
            f.write_outside(path, "someone else's text", earlier(&f, path));
            if notified {
                f.kits.changed_on_disk(path).await;
            } else {
                f.kits.open(Caller::User, path).await.expect("opens");
            }
            if known {
                let told = f.ok("sameversion_inspect", json!({ "path": path, "basis": seen["revision"] })).await;
                assert_eq!(told["others"]["unnamed"], json!({ "Note": { "changed": 1 } }), "{told}");
            } else {
                let stale = json!({ "path": path, "basis": seen["revision"], "steps": [append(" stale")] });
                let refused = f.refused("sameversion_run", stale).await;
                assert_eq!(refused["error"]["code"], "conflict", "{refused}");
                assert_eq!(refused["conflicts"][0]["reason"], "unknown", "{refused}");
                assert_eq!(f.read(path), "someone else's text", "nothing ran");
            }
            let now = f.ok("sameversion_inspect", json!({ "path": path })).await;
            assert_eq!(now["details"]["text"], "someone else's text", "{now}");
            f.shutdown().await;
        }
    }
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

/// regressions/issue-host-change-in-person-undo: a host's change is no undo step of the person. After it
/// their undo takes back their own last step, and what the host wrote stays.
#[tokio::test]
async fn system_a_hosts_write_leaves_the_persons_undo_their_own_step() {
    let Some(f) = Fixture::new("hostundo", "", &[("a.hostundo", "hello")]) else { return };
    let (kit, path) = ("kit.hostundo", "a.hostundo");
    let id = f.kits.open(Caller::User, path).await.unwrap_or_else(|err| panic!("{err}")).document_id;
    let text = |text: &str| Map::from_iter([("text".to_owned(), json!(text))]);
    f.kits.execute(Caller::User, kit, &id, "text.append", text(" mine")).await.unwrap_or_else(|err| panic!("{err}"));
    f.kits
        .execute_as(Caller::User, Origin::System, Some("emailsync"), kit, &id, "text.append", text(" synced"))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let undone = f.kits.execute(Caller::User, kit, &id, "edit.undo", Map::new()).await.unwrap_or_else(|err| panic!("{err}"));
    assert!(!undone.document.unwrap_or_else(|| panic!("no document")).can_undo, "the host's change is no step to undo");
    f.kits.save(Caller::User, kit, &id).await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(f.read(path), "hello synced");
    f.shutdown().await;
}

/// The person's insertions, then where the host puts its `!`, then the text without the person's.
type Case = (&'static [(usize, &'static str)], usize, &'static str);

/// regressions/issue-host-change-in-person-undo: what a host puts into the text stays at its place when the
/// person takes back what they put before it, behind it or around it.
#[tokio::test]
async fn system_a_hosts_text_stays_at_its_place_when_the_person_takes_theirs_back() {
    let Some(f) = Fixture::new("hostplace", "KITION_KIT_MOCK_TEXT_INSERT=1", &[("a.hostplace", "abc")]) else { return };
    let (kit, path) = ("kit.hostplace", "a.hostplace");
    let id = f.kits.open(Caller::User, path).await.unwrap_or_else(|err| panic!("{err}")).document_id;
    let insert = |at: usize, text: &str| Map::from_iter([("at".to_owned(), json!(at)), ("text".to_owned(), json!(text))]);
    let whole = || Map::from_iter([("text".to_owned(), json!("abc"))]);
    let cases: [Case; 7] = [
        (&[(0, "X")], 2, "a!bc"),
        (&[(3, "X")], 1, "a!bc"),
        (&[(1, "XYZ")], 2, "a!bc"),
        (&[(0, "X"), (3, "YZ")], 5, "ab!c"),
        (&[(3, "X")], 4, "abc!"),
        // Behind the person's `a`, which is like the one that was there.
        (&[(0, "a")], 1, "!abc"),
        (&[(3, "c"), (1, "aa")], 3, "a!bc"),
    ];
    for (persons, at, left) in cases {
        for (at, text) in persons {
            f.kits.execute(Caller::User, kit, &id, "text.insert", insert(*at, text)).await.unwrap_or_else(|err| panic!("{err}"));
        }
        let host = f.kits.execute_as(Caller::User, Origin::System, Some("emailsync"), kit, &id, "text.insert", insert(at, "!")).await;
        host.unwrap_or_else(|err| panic!("{err}"));
        for _ in persons {
            f.kits.execute(Caller::User, kit, &id, "edit.undo", Map::new()).await.unwrap_or_else(|err| panic!("{err}"));
        }
        f.kits.save(Caller::User, kit, &id).await.unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(f.read(path), left, "{persons:?}, `!` at {at}");
        // Back to where it began, for the next.
        f.kits.execute_as(Caller::User, Origin::System, None, kit, &id, "text.clear", Map::new()).await.unwrap_or_else(|err| panic!("{err}"));
        f.kits.execute_as(Caller::User, Origin::System, None, kit, &id, "text.append", whole()).await.unwrap_or_else(|err| panic!("{err}"));
    }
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

// ---- Work no file holds yet, when a call is cancelled and when the host stops ----

/// Waits until the mock kit says that the request it is to hold has come (`KITION_KIT_MOCK_WAITS`, the
/// file `told`).
async fn holds(told: &Path) {
    let waiting = told.with_extension("waiting");
    for _ in 0..2000 {
        if waiting.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no request came to the kit for 20 seconds: there is no {}", waiting.display());
}

/// A call's MCP message, `id` naming it.
fn tool_call(id: u32, tool: &str, input: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": tool, "arguments": input } })
}

#[tokio::test]
async fn a_cancelled_run_leaves_the_unsaved_work_of_earlier_calls() {
    let signals = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let told = signals.path().join("wait");
    let Some(f) = Fixture::new("keepswork", &format!("KITION_KIT_MOCK_WAITS='{}'", told.display()), &[("a.keepswork", "hello")]) else { return };
    let path = "a.keepswork";
    let run = |steps: &[&str], save: bool| json!({ "path": path, "steps": steps.iter().map(|text| append(text)).collect::<Vec<_>>(), "save": save });
    f.ok("keepswork_run", run(&[" one"], false)).await;

    let session = kition_kits::mcp::Session::single_message();
    let options = tools::CallOptions::default();
    std::fs::write(&told, "").unwrap_or_else(|err| panic!("{err}"));
    let cancelled = tool_call(7, "keepswork_run", &run(&[" two", " three"], false));
    let call = kition_kits::mcp::handle_in(&f.kits, &session, &cancelled, options);
    let cancel = async {
        holds(&told).await;
        let notice = json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 7 } });
        assert!(kition_kits::mcp::handle_in(&f.kits, &session, &notice, options).await.is_none());
        std::fs::remove_file(&told).unwrap_or_else(|err| panic!("{err}"));
    };
    let (answer, ()) =
        tokio::time::timeout(Duration::from_secs(30), async { tokio::join!(call, cancel) }).await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(answer.unwrap_or_default()["error"]["code"], -32800, "the caller is told that its call was cancelled");

    // The first run's step is there, unsaved, and the cancelled run's is not.
    assert_eq!(f.read(path), "hello");
    f.ok("keepswork_run", run(&[" four"], true)).await;
    assert_eq!(f.read(path), "hello one four");
    f.shutdown().await;
}

/// What `call` answers when it is cancelled by `cancel` while the kit holds its request `method`
/// (`KITION_KIT_MOCK_WAITS`, the file `told`).
async fn cancelled_at<T>(told: &Path, method: &str, call: impl Future<Output = T>, cancel: impl AsyncFnOnce()) -> T {
    let _ = std::fs::remove_file(told.with_extension("waiting"));
    std::fs::write(told, method).unwrap_or_else(|err| panic!("{err}"));
    let stop = async {
        holds(told).await;
        cancel().await;
        std::fs::remove_file(told).unwrap_or_else(|err| panic!("{err}"));
    };
    let both = async { tokio::join!(call, stop) };
    tokio::time::timeout(Duration::from_secs(30), both).await.unwrap_or_else(|err| panic!("{err}")).0
}

/// The answer to an MCP call of `tool` that is cancelled so.
async fn cancelled_call(f: &Fixture, told: &Path, method: &str, tool: &str, input: &Value) -> Value {
    let session = kition_kits::mcp::Session::single_message();
    let options = tools::CallOptions::default();
    let message = tool_call(7, tool, input);
    let cancel = async || {
        let notice = json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 7 } });
        assert!(kition_kits::mcp::handle_in(&f.kits, &session, &notice, options).await.is_none());
    };
    let call = kition_kits::mcp::handle_in(&f.kits, &session, &message, options);
    cancelled_at(told, method, call, cancel).await.unwrap_or_default()
}

/// A batch of a cancelled call that the kit ran all the same is taken back before the file is saved, and
/// what an earlier call left unsaved stays.
#[tokio::test]
async fn a_cancelled_batch_saves_nothing_and_leaves_the_unsaved_work_of_earlier_calls() {
    let signals = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let told = signals.path().join("wait");
    let env = format!("KITION_KIT_MOCK_WAITS='{}'", told.display());
    let Some(f) = Fixture::new("cancelbatch", &env, &[("a.cancelbatch", "hello")]) else { return };
    let path = "a.cancelbatch";
    f.ok("cancelbatch_run", json!({ "path": path, "steps": [append(" one")], "save": false })).await;

    let (cancel, cancelled) = tokio::sync::watch::channel(false);
    let control = kition_kit_host::client::RequestControl::new(cancelled, None);
    let ops = json!([{ "op": "set", "target": "root", "field": "text", "value": "theirs" }]);
    let batch = control.scope(f.call("cancelbatch_batch", json!({ "path": path, "ops": ops })));
    let answer = cancelled_at(&told, "model.batch", batch, async || cancel.send(true).unwrap_or_else(|err| panic!("{err}"))).await;
    let failed = answer.expect_err("the call was cancelled");
    assert_eq!(failed["error"]["code"], "cancelled", "{failed}");
    assert_eq!(f.read(path), "hello", "nothing was saved");
    f.ok("cancelbatch_run", json!({ "path": path, "steps": [append(" two")] })).await;
    assert_eq!(f.read(path), "hello one two");
    f.shutdown().await;
}

/// A cancellation that comes while the file is being saved is too late: the caller is told what was done,
/// and does not do it again.
#[tokio::test]
async fn a_call_cancelled_while_it_saves_answers_what_it_saved() {
    let signals = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let told = signals.path().join("wait");
    let env = format!("KITION_KIT_MOCK_WAITS='{}'", told.display());
    let Some(f) = Fixture::new("cancelsaved", &env, &[("a.cancelsaved", "hello")]) else { return };
    let path = "a.cancelsaved";
    f.ok("cancelsaved_run", json!({ "path": path, "steps": [append(" one")], "save": false })).await;
    let run = json!({ "path": path, "steps": [append(" two")] });
    let answer = cancelled_call(&f, &told, "file.save", "cancelsaved_run", &run).await;
    assert_eq!(answer["result"]["structuredContent"]["saved"], true, "{answer}");
    assert_eq!(f.read(path), "hello one two");
    f.shutdown().await;
}

/// A cancelled run whose undo leaves something behind is not told as cancelled: that says that nothing of
/// it is left.
#[tokio::test]
async fn a_cancelled_run_that_is_not_all_taken_back_says_so() {
    let signals = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let told = signals.path().join("wait");
    let env = format!("KITION_KIT_MOCK_UNDO=leave KITION_KIT_MOCK_WAITS='{}'", told.display());
    let Some(f) = Fixture::new("cancelleaves", &env, &[("a.cancelleaves", "hello")]) else { return };
    let path = "a.cancelleaves";
    f.ok("cancelleaves_run", json!({ "path": path, "steps": [append(" one")], "save": false })).await;
    let run = json!({ "path": path, "steps": [append(" two"), append(" three")] });
    let answer = cancelled_call(&f, &told, "", "cancelleaves_run", &run).await;
    let error = &answer["result"]["structuredContent"]["error"];
    assert_eq!(error["code"], "failed", "{answer}");
    assert!(error["message"].as_str().is_some_and(|message| message.contains("not all rolled back")), "{answer}");
    f.shutdown().await;
}

#[tokio::test]
async fn a_host_that_stops_keeps_the_work_a_changed_file_cannot_take() {
    let Some(f) = Fixture::new("stopkeeps", "", &[("a.stopkeeps", "hello"), ("b.stopkeeps", "hello")]) else { return };
    for path in ["a.stopkeeps", "b.stopkeeps"] {
        f.ok("stopkeeps_run", json!({ "path": path, "steps": [append(" mine")], "save": false })).await;
    }
    f.write_outside("a.stopkeeps", "theirs", SystemTime::now() + Duration::from_secs(5));
    assert_eq!(f.kits.shutdown().await, Vec::<String>::new(), "nothing was lost");
    assert_eq!(f.read("a.stopkeeps"), "theirs", "the other program's file is as it left it");
    assert_eq!(f.read("a (unsaved changes).stopkeeps"), "hello mine");
    assert_eq!(f.read("b.stopkeeps"), "hello mine", "a file nobody changed takes its own work");
    assert!(!f.file("b (unsaved changes).stopkeeps").exists());
}

#[tokio::test]
async fn a_host_that_stops_says_what_it_could_keep_nowhere() {
    let Some(f) = Fixture::new("stoploses", "", &[("a.stoploses", "hello")]) else { return };
    f.ok("stoploses_run", json!({ "path": "a.stoploses", "steps": [append(" mine")], "save": false })).await;
    f.write_outside("a.stoploses", "theirs", SystemTime::now() + Duration::from_secs(5));
    // Every name the copy could have is taken.
    for number in 1..100 {
        let count = if number == 1 { String::new() } else { format!(" {number}") };
        std::fs::write(f.file(&format!("a (unsaved changes{count}).stoploses")), "").unwrap_or_else(|err| panic!("{err}"));
    }
    let lost = f.kits.shutdown().await;
    assert!(lost.len() == 1 && lost[0].contains("the unsaved changes of `a.stoploses` were not kept"), "{lost:?}");
    assert_eq!(f.read("a.stoploses"), "theirs");
}

/// The host stops while a cancelled run is still taking its steps back: it waits for that, so the file
/// gets the work from before the run and nothing of the run.
#[tokio::test]
async fn a_host_that_stops_saves_no_part_of_a_run_that_goes_on() {
    let signals = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let told = signals.path().join("wait");
    let Some(f) = Fixture::new("stopwaits", &format!("KITION_KIT_MOCK_WAITS='{}'", told.display()), &[("a.stopwaits", "hello")]) else { return };
    let run = |steps: &[&str]| json!({ "path": "a.stopwaits", "steps": steps.iter().map(|text| append(text)).collect::<Vec<_>>(), "save": false });
    f.ok("stopwaits_run", run(&[" one"])).await;

    let session = kition_kits::mcp::Session::single_message();
    let options = tools::CallOptions::default();
    std::fs::write(&told, "").unwrap_or_else(|err| panic!("{err}"));
    let cancelled = tool_call(7, "stopwaits_run", &run(&[" two", " three"]));
    let call = kition_kits::mcp::handle_in(&f.kits, &session, &cancelled, options);
    let stop = async {
        holds(&told).await;
        let notice = json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 7 } });
        assert!(kition_kits::mcp::handle_in(&f.kits, &session, &notice, options).await.is_none());
        let end = async {
            // The host is asked to stop while the step is under way.
            tokio::time::sleep(Duration::from_millis(100)).await;
            std::fs::remove_file(&told).unwrap_or_else(|err| panic!("{err}"));
        };
        tokio::join!(f.kits.shutdown(), end).0
    };
    let (_, lost) = tokio::time::timeout(Duration::from_secs(30), async { tokio::join!(call, stop) }).await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(lost, Vec::<String>::new());
    assert_eq!(f.read("a.stopwaits"), "hello one");
}

/// Another program makes the file of the name the work is about to get: it is left as it is, and the work
/// gets the next name.
#[tokio::test]
async fn a_host_that_stops_replaces_no_file_with_the_work_it_keeps() {
    let signals = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let told = signals.path().join("wait");
    let env = format!("KITION_KIT_MOCK_WAITS='{}'", told.display());
    let Some(f) = Fixture::new("stopbeside", &env, &[("a.stopbeside", "hello")]) else { return };
    f.ok("stopbeside_run", json!({ "path": "a.stopbeside", "steps": [append(" mine")], "save": false })).await;
    f.write_outside("a.stopbeside", "theirs", SystemTime::now() + Duration::from_secs(5));
    std::fs::write(&told, "file.saveAs").unwrap_or_else(|err| panic!("{err}"));
    let other = async {
        holds(&told).await;
        std::fs::write(f.file("a (unsaved changes).stopbeside"), "another host's").unwrap_or_else(|err| panic!("{err}"));
        std::fs::remove_file(&told).unwrap_or_else(|err| panic!("{err}"));
    };
    let (lost, ()) = tokio::join!(f.kits.shutdown(), other);
    assert_eq!(lost, Vec::<String>::new());
    assert_eq!(f.read("a (unsaved changes).stopbeside"), "another host's");
    assert_eq!(f.read("a (unsaved changes 2).stopbeside"), "hello mine");
}

/// regressions/issue-same-size-and-time: another program puts content of the same size in the file and
/// sets its old time again. The next write is refused once and then runs on what the file holds; it
/// ran on, and saved, what the kit had read before.
#[tokio::test]
async fn a_change_that_keeps_the_size_and_the_time_of_a_file_is_seen() {
    let Some(f) = Fixture::new("sametime", "", &[("a.sametime", "hello")]) else { return };
    let path = "a.sametime";
    f.ok("sametime_inspect", json!({ "path": path })).await;
    let time = f.modified(path);
    // Past the tick of the file system's clock.
    tokio::time::sleep(Duration::from_millis(20)).await;
    f.write_outside(path, "HELLO", time);
    assert_eq!(f.modified(path), time);
    let run = json!({ "path": path, "steps": [append(" one")] });
    let refused = f.refused("sametime_run", run.clone()).await;
    assert!(refused["changedOutside"].is_object(), "{refused}");
    f.ok("sametime_run", run).await;
    assert_eq!(f.read(path), "HELLO one");
    f.shutdown().await;
}

/// The kit's process that saw such a change ends as idle, and the next one gives the file the version its
/// time and size say. The file is still as the agent's last call left it, which what it holds says: the
/// write runs.
#[tokio::test]
async fn a_change_that_keeps_the_size_and_the_time_is_told_once_whatever_process_reads_the_file() {
    let Some(f) = Fixture::new("sametimeidle", "KITION_KIT_MOCK_SCHEMA=none", &[("a.sametimeidle", "hello")]) else { return };
    let path = "a.sametimeidle";
    f.ok("sametimeidle_inspect", json!({ "path": path })).await;
    let time = f.modified(path);
    // Past the tick of the file system's clock.
    tokio::time::sleep(Duration::from_millis(20)).await;
    f.write_outside(path, "HELLO", time);
    let run = json!({ "path": path, "steps": [append(" one")] });
    let refused = f.refused("sametimeidle_run", run.clone()).await;
    assert!(refused["changedOutside"].is_object(), "{refused}");
    f.kits.close_file(path).await;
    f.ok("sametimeidle_run", run).await;
    assert_eq!(f.read(path), "HELLO one");
    f.shutdown().await;
}

/// regressions/issue-changed-while-checked: another program changes the file while a run that saves
/// nothing is at its steps. The next write is refused once, as after any change: the run's end took the
/// change for one the agent knows of.
#[tokio::test]
async fn a_change_during_a_run_that_saves_nothing_is_told_to_the_next_write() {
    let signals = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let told = signals.path().join("wait");
    let env = format!("KITION_KIT_MOCK_PARTS=slides KITION_KIT_MOCK_WAITS='{}'", told.display());
    let Some(f) = Fixture::new("duringrun", &env, &[("a.duringrun", "hello")]) else { return };
    let path = "a.duringrun";
    f.ok("duringrun_inspect", json!({ "path": path })).await;
    std::fs::write(&told, "").unwrap_or_else(|err| panic!("{err}"));
    let change = async {
        holds(&told).await;
        f.write_outside(path, "theirs", SystemTime::now() + Duration::from_secs(5));
        std::fs::remove_file(&told).unwrap_or_else(|err| panic!("{err}"));
    };
    let look = json!({ "path": path, "steps": [{ "command": "slide.inspect", "params": { "index": 0 } }], "save": false });
    tokio::join!(f.ok("duringrun_run", look), change);
    let run = json!({ "path": path, "steps": [append(" one")] });
    let refused = f.refused("duringrun_run", run.clone()).await;
    assert!(refused["changedOutside"].is_object(), "{refused}");
    assert_eq!(f.read(path), "theirs", "nothing was run");
    f.ok("duringrun_run", run).await;
    assert_eq!(f.read(path), "theirs one");
    f.shutdown().await;
}

/// regressions/issue-changed-while-checked: another program changes the file after a run was checked
/// against it and before its first step. The run is checked again, on what the file holds now; it ran on
/// the new file as if that had been checked, and its answer said nothing.
#[tokio::test]
async fn a_run_whose_file_changes_while_it_is_checked_is_checked_again() {
    let signals = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let told = signals.path().join("wait");
    let Some(f) = Fixture::new("overtaken", &format!("KITION_KIT_MOCK_WAITS='{}'", told.display()), &[("a.overtaken", "hello")]) else { return };
    let path = "a.overtaken";
    f.ok("overtaken_inspect", json!({ "path": path })).await;
    let run = json!({ "path": path, "steps": [append(" one")] });
    // The kit is asked for its editor state between the check of the file and the run.
    std::fs::write(&told, "context.get").unwrap_or_else(|err| panic!("{err}"));
    let change = async {
        holds(&told).await;
        f.write_outside(path, "theirs", SystemTime::now() + Duration::from_secs(5));
        std::fs::remove_file(&told).unwrap_or_else(|err| panic!("{err}"));
    };
    let (refused, ()) = tokio::join!(f.refused("overtaken_run", run.clone()), change);
    assert!(refused["changedOutside"].is_object(), "the agent is told of the change: {refused}");
    assert_eq!(f.read(path), "theirs", "nothing was run");
    f.ok("overtaken_run", run).await;
    assert_eq!(f.read(path), "theirs one");
    f.shutdown().await;
}
