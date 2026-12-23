// Copied from kition-sdk crates/kition-kits/tests/late_launch.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A kit that does not report ready within the host's limit ends the call it was started for: the
//! agent reads that the kit could not start, that nothing was run, and that the same call may be made
//! again. The next request starts the kit once more, so a call that dropped the failure went on without
//! what it reads first: an inspect answered a `revision` with no state behind it, and the agent's next
//! write was refused as changed "in a way this server cannot describe", or passed over a change.
//!
//! The late launch is the mock's (`KITION_KIT_MOCK_LATE`) under a limit of two seconds; every launch that
//! has to be in time has the usual limit.
//!
//! Case: `sdk.agent.late-launch/told`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kition_kits::control::Limits;
use kition_kits::{KitDefinition, KitManager, tools};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;

fn records() -> Value {
    json!({ "items": [
        { "key": "A", "name": "Alpha", "data": { "members": [] }, "extra": 1 },
        { "key": "B", "name": "Beta", "data": { "members": [] }, "extra": 2 }
    ], "other": [] })
}

struct Fixture {
    kits: KitManager,
    name: String,
    dir: tempfile::TempDir,
}

impl Fixture {
    /// The mock kit as `kit.<name>` with its object model, on a workspace with `a.<name>`. The kit's
    /// command list, which a process reads once, is read already unless `cold`.
    async fn new(name: &str, cold: bool) -> Self {
        let manifest = json!({
            "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
            "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
            "agent": { "prefix": name, "tools": "document", "objectModel": true, "batch": true },
            "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
        });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("kition-mock.sh");
        let (late, state) = (dir.path().join("late"), dir.path().join("state.json"));
        std::fs::write(&state, r#"{"mode":1}"#).unwrap();
        let env = format!(
            "KITION_KIT_MOCK_AS=kit.{name}:{name} KITION_KIT_MOCK_ORDER=matrix KITION_KIT_MOCK_LATE='{}' KITION_KIT_MOCK_EDITOR_FILE='{}'",
            late.display(),
            state.display()
        );
        std::fs::write(&script, format!("#!/bin/sh\n{env} exec '{}' \"$@\"\n", mock.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        // macOS checks a new script when it first starts, one script at a time: done here, so that only
        // the launch meant to be late is. Without a host's argument the mock ends at once. On Linux a new
        // script is busy for a moment when another test started a process while it was being written.
        let start = || std::process::Command::new(&script).stderr(std::process::Stdio::null()).status();
        let mut tries = 0;
        while let Err(error) = start() {
            tries += 1;
            assert!(error.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50, "{error}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let manager = |folder: &str| {
            let folder = dir.path().join(folder);
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join(format!("a.{name}")), records().to_string()).unwrap();
            KitManager::new(Some(folder), vec![(kit, Some(script.clone()))])
        };
        if !cold {
            let other = Self { kits: manager("other"), name: name.to_owned(), dir: tempfile::tempdir().unwrap() };
            other.call("inspect", json!({})).await.unwrap_or_else(|error| panic!("{error}"));
            other.kits.shutdown().await;
        }
        Self { kits: manager("work"), name: name.to_owned(), dir }
    }

    async fn call(&self, action: &str, mut input: Value) -> Result<Value, Value> {
        input["path"] = json!(format!("a.{}", self.name));
        match tools::call(&self.kits, &format!("{}_{action}", self.name), &input).await {
            Some(Ok(output)) => Ok(output.output),
            Some(Err(error)) => Err(error.structured()),
            None => panic!("{action} is not a kit tool"),
        }
    }

    /// The call with the next launch late, and the limit it passes; the usual limit holds again after it.
    async fn call_late(&self, action: &str, input: Value) -> Result<Value, Value> {
        std::fs::write(self.late(), "").unwrap();
        self.limit(Limits { call_timeout: Duration::from_secs(2), ..Limits::default() });
        let answer = self.call(action, input).await;
        self.limit(Limits::default());
        let _ = std::fs::remove_file(self.late());
        answer
    }

    /// An agent's inspect whose launch is late: made again when the answer says so.
    async fn revision_after_a_late_launch(&self) -> String {
        let seen = match self.call_late("inspect", json!({})).await {
            Err(failed) if failed["error"]["retryable"] == true => self.call("inspect", json!({})).await,
            answered => answered,
        };
        let seen = seen.unwrap_or_else(|error| panic!("{error}"));
        seen["revision"].as_str().unwrap_or_else(|| panic!("inspect answers a revision: {seen}")).to_owned()
    }

    fn limit(&self, limits: Limits) {
        let _ = self.kits.clone().with_limits(limits).unwrap();
    }

    fn late(&self) -> PathBuf {
        self.dir.path().join("late")
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join("work").join(format!("a.{}", self.name))
    }

    /// Record B as another program changes it.
    fn change_b_outside(&self) {
        let mut changed = records();
        changed["items"][1]["extra"] = json!(9);
        write_outside(&self.file(), &changed.to_string());
    }
}

/// Writes the file with a time of its own, so that the change shows whatever the clock's step is.
fn write_outside(file: &Path, text: &str) {
    let at = std::fs::metadata(file).unwrap().modified().unwrap() - Duration::from_secs(3600);
    std::fs::write(file, text).unwrap();
    std::fs::File::options().write(true).open(file).unwrap().set_modified(at).unwrap();
}

fn set_a() -> Value {
    json!([{ "op": "set", "target": "A", "field": "name", "value": "Mine" }])
}

/// Whichever launch is late, the first one of the server (the kit's command list) or the document's.
#[tokio::test]
async fn a_kit_that_did_not_start_in_time_ends_the_call_which_can_be_made_again() {
    let write = json!([{ "command": "matrix.write", "params": { "item": "A", "value": "Written" } }]);
    let calls = [
        ("inspect", json!({})),
        ("query", json!({})),
        ("check", json!({})),
        ("run", json!({ "steps": write })),
        ("batch", json!({ "ops": set_a() })),
    ];
    let mut cases = tokio::task::JoinSet::new();
    for (action, input) in calls {
        for cold in [true, false] {
            let input = input.clone();
            cases.spawn(async move {
                let f = Fixture::new(&format!("late{action}{}", if cold { "cold" } else { "warm" }), cold).await;
                let failed = f.call_late(action, input.clone()).await.expect_err("the kit did not start in time");
                let error = &failed["error"];
                assert_eq!((&error["code"], &error["retryable"]), (&json!("unavailable"), &json!(true)), "{action}: {failed}");
                let message = error["message"].as_str().unwrap();
                assert!(message.contains("could not start: the kit did not report ready within 2s"), "{action}: {message}");
                assert!(message.ends_with("Nothing was run: make the same call again."), "{action}: {message}");
                assert_eq!(std::fs::read_to_string(f.file()).unwrap(), records().to_string(), "{action}: nothing was written");
                f.call(action, input).await.unwrap_or_else(|error| panic!("{action} again: {error}"));
                f.kits.shutdown().await;
            });
        }
    }
    while let Some(case) = cases.join_next().await {
        case.unwrap();
    }
}

/// The revision of such an inspect has the document's state behind it: a write on it is told what
/// another program changed, and applies when that is something else.
#[tokio::test]
async fn a_write_after_a_late_launch_is_told_what_changed_in_the_file() {
    let f = Fixture::new("latebasis", false).await;
    let basis = f.revision_after_a_late_launch().await;
    f.change_b_outside();
    let wrote = f.call("batch", json!({ "basis": basis, "ops": set_a() })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(wrote["others"]["changed"][0]["id"], "B", "{wrote}");
    f.kits.shutdown().await;
}

/// So has the editor's state: a command that reads the current mode does not run once it changed.
#[tokio::test]
async fn a_write_after_a_late_launch_holds_the_editor_state_it_read() {
    let f = Fixture::new("latestate", false).await;
    let basis = f.revision_after_a_late_launch().await;
    std::fs::write(f.dir.path().join("state.json"), r#"{"mode":2}"#).unwrap();
    let steps = json!([{ "command": "matrix.mode", "params": { "item": "A", "hold": [] } }]);
    let refused = f.call("run", json!({ "basis": basis, "steps": steps })).await.expect_err("the mode changed");
    assert_eq!((&refused["error"]["code"], &refused["conflicts"][0]["reason"]), (&json!("conflict"), &json!("changed")), "{refused}");
    f.kits.shutdown().await;
}

/// A kit started again for a file that changed meanwhile, late: the change is not lost with the call.
#[tokio::test]
async fn a_change_of_the_file_is_still_found_after_a_late_restart() {
    let f = Fixture::new("laterestart", false).await;
    let seen = f.call("inspect", json!({})).await.unwrap_or_else(|error| panic!("{error}"));
    f.kits.shutdown().await;
    f.change_b_outside();
    let changed = std::fs::read_to_string(f.file()).unwrap();
    let write = json!({ "basis": seen["revision"], "ops": set_a() });
    let failed = f.call_late("batch", write.clone()).await.expect_err("the kit did not start in time");
    assert_eq!(failed["error"]["code"], "unavailable", "{failed}");
    assert_eq!(std::fs::read_to_string(f.file()).unwrap(), changed, "nothing was written");
    let wrote = f.call("batch", write).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!((&wrote["others"]["by"], &wrote["others"]["changed"][0]["id"]), (&json!(["outside"]), &json!("B")), "{wrote}");
    f.kits.shutdown().await;
}
