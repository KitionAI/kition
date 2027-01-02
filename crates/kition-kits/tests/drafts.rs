// Copied from kition-sdk crates/kition-kits/tests/drafts.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Headless drafts through `kition-kits-mcp`, as an integrator runs them (KHP A12 to
//! A15): with `--drafts`, the agent's edits go to a draft in the file's document data (`.kition/data/<fileId>/drafts/`)
//! and leave the file alone; the agent checks the draft and asks for review; the person lists,
//! compares, and merges it with `kition-kits-mcp drafts`, which is refused while the file changed
//! since the draft forked. Merge and discard are never tools.
//!
//! The SDK's mock executable exercises these paths with a synthetic manifest. A kit whose headless executable forks the file's
//! KDM state (`model.export`, then `model.open`) keeps KDM state drafts; one whose KDM state does not
//! fork keeps a copy of the file and says why in `draft.json` (`kdmStateError`).
//!
//! The kits stand in for the mock through shell-script launchers, so these tests run on Unix.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};

const MCP: &str = env!("CARGO_BIN_EXE_kition-kits-mcp");

struct Case {
    prefix: &'static str,
    fixture: &'static str,
    step: fn() -> Value,
    mode: &'static str,
}

const CASES: &[Case] = &[Case {
    prefix: "example",
    fixture: "Plan.example",
    step: || json!({ "command": "text.append", "params": { "text": "# Agenda\n\n" } }),
    mode: "kdmState",
}];

fn kdm_state_kit() -> (tempfile::TempDir, PathBuf) {
    let mock = mock_binary().expect("build kition-kit-mock first");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("kit.json"), include_str!("support/example.json")).unwrap();
    std::fs::write(dir.path().join("Plan.example"), "plan").unwrap();
    let executable = dir.path().join("kition-example");
    std::fs::write(
        &executable,
        format!(
            "#!/bin/sh\nKITION_KIT_MOCK_AS=kit.example:example KITION_KIT_MOCK_VERSION=0.1.0 KITION_KIT_MOCK_KDM_STATE=full exec '{}' \"$@\"\n",
            mock.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, executable)
}

fn sha256(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Server {
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Server {
    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let message = json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params });
        self.stdin.write_all(format!("{message}\n").as_bytes()).await.unwrap_or_else(|err| panic!("{err}"));
        let line = tokio::time::timeout(std::time::Duration::from_secs(120), self.lines.next_line())
            .await
            .unwrap_or_else(|_| panic!("{method} timed out"))
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("the server closed its output"));
        serde_json::from_str(&line).unwrap_or_else(|err| panic!("{err}: {line}"))
    }

    async fn tool(&mut self, name: &str, arguments: Value) -> Value {
        let answer = self.request("tools/call", json!({ "name": name, "arguments": arguments })).await;
        answer["result"].clone()
    }
}

/// `kition-kits-mcp drafts <args>`: its JSON and whether it succeeded.
async fn drafts(workspace: &Path, executable: &Path, args: &[&str]) -> (Value, bool) {
    let output = tokio::process::Command::new(MCP)
        .arg("drafts")
        .args(args)
        .arg("--workspace")
        .arg(workspace)
        .arg("--kit")
        .arg(executable)
        .output()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let text = String::from_utf8_lossy(&output.stdout);
    let json = serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}: {text}"));
    (json, output.status.success())
}

#[tokio::test]
async fn an_agent_drafts_headless_and_the_person_merges() {
    let (kit, executable) = kdm_state_kit();
    for case in CASES {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let workspace = dir.path();
        let fixture = kit.path().join(case.fixture);
        let file = workspace.join(case.fixture);
        std::fs::copy(&fixture, &file).unwrap_or_else(|err| panic!("{err}"));
        let original = sha256(&file);

        let mut child = tokio::process::Command::new(MCP)
            .arg("--workspace")
            .arg(workspace)
            .arg("--kit")
            .arg(&executable)
            .arg("--drafts")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap_or_else(|err| panic!("{err}"));
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            panic!("no pipes");
        };
        let mut server = Server { stdin, lines: BufReader::new(stdout).lines(), next: 0 };
        server.request("initialize", json!({ "protocolVersion": "2025-06-18" })).await;
        let listed = server.request("tools/list", json!({})).await;
        let names: Vec<&str> = listed["result"]["tools"].as_array().into_iter().flatten().filter_map(|tool| tool["name"].as_str()).collect();
        assert!(!names.iter().any(|name| name.contains("merge") || name.contains("discard")), "{names:?}");

        let path = case.fixture;
        let missing = server.tool(&format!("{}_draft_ready", case.prefix), json!({ "path": path })).await;
        assert_eq!(missing["structuredContent"]["error"]["code"], "draft-required", "{missing}");

        // `--drafts`: an edit without `draft` goes to a draft.
        let ran = server.tool(&format!("{}_run", case.prefix), json!({ "path": path, "steps": [(case.step)()] })).await;
        assert_eq!(ran["isError"], false, "{ran}");
        assert_eq!(ran["structuredContent"]["draft"]["state"], "open", "{ran}");
        assert!(ran["structuredContent"]["draft"]["version"].is_string(), "{ran}");
        assert_eq!(sha256(&file), original, "the file is unchanged until the person merges");
        let checked = server.tool(&format!("{}_check", case.prefix), json!({ "path": path, "draft": true })).await;
        assert_eq!(checked["isError"], false, "{checked}");
        assert!(checked["content"][0]["text"].as_str().unwrap_or_default().contains("your draft"), "{checked}");
        let ready = server.tool(&format!("{}_draft_ready", case.prefix), json!({ "path": path })).await;
        assert_eq!(ready["structuredContent"]["state"], "ready", "{ready}");
        drop(server);
        let _ = child.kill().await;

        let (listed, ok) = drafts(workspace, &executable, &["list"]).await;
        assert!(ok, "{listed}");
        assert_eq!(listed["drafts"][0]["path"], path);
        assert_eq!(listed["drafts"][0]["state"], "ready");
        assert_eq!(listed["drafts"][0]["mode"], case.mode);
        assert_eq!(listed["drafts"][0]["stale"], false);

        let (compared, ok) = drafts(workspace, &executable, &["compare", path]).await;
        assert!(ok, "{compared}");
        if case.mode == "kdmState" {
            let listed = |side: &str| compared["diff"][side].as_array().is_some_and(|objects| !objects.is_empty());
            assert!(listed("changed") || listed("created"), "{compared}");
        } else {
            assert!(compared["diff"].is_null() && compared["diffUnavailable"].is_string(), "{compared}");
        }

        // The file changes under the draft: merging would drop that, so it is refused.
        let mut changed = std::fs::read(&file).unwrap_or_default();
        let kept = changed.clone();
        changed.push(b'\n');
        std::fs::write(&file, &changed).unwrap_or_else(|err| panic!("{err}"));
        let (refused, ok) = drafts(workspace, &executable, &["merge", path]).await;
        assert!(!ok);
        assert_eq!(refused["error"]["code"], "stale", "{refused}");
        std::fs::write(&file, &kept).unwrap_or_else(|err| panic!("{err}"));

        let (merged, ok) = drafts(workspace, &executable, &["merge", path]).await;
        assert!(ok, "{merged}");
        assert_ne!(sha256(&file), original, "the draft is the file now");
        let (listed, _) = drafts(workspace, &executable, &["list"]).await;
        assert_eq!(listed["drafts"], json!([]), "a merged draft closes");
        let (gone, ok) = drafts(workspace, &executable, &["discard", path]).await;
        assert!(!ok);
        assert_eq!(gone["error"]["code"], "not-found");
    }
}

/// A draft the person merged in another process (`drafts merge` from the command line, while the
/// server that drafted it keeps running) is gone for the server too: the agent's next draft of the
/// file forks a new one. The server kept the merged draft's document and edited it, and then had
/// no folder to store it in: `draft-required`.
#[tokio::test]
async fn a_draft_merged_by_another_process_leaves_room_for_the_next() {
    let (kit, executable) = kdm_state_kit();
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let workspace = dir.path();
    let file = workspace.join("Plan.example");
    std::fs::copy(kit.path().join("Plan.example"), &file).unwrap_or_else(|err| panic!("{err}"));
    let mut child = tokio::process::Command::new(MCP)
        .arg("--workspace")
        .arg(workspace)
        .arg("--kit")
        .arg(&executable)
        .arg("--drafts")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap_or_else(|err| panic!("{err}"));
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        panic!("no pipes");
    };
    let mut server = Server { stdin, lines: BufReader::new(stdout).lines(), next: 0 };
    server.request("initialize", json!({ "protocolVersion": "2025-06-18" })).await;
    let step = || json!({ "command": "text.append", "params": { "text": "# Agenda\n\n" } });

    let first = server.tool("example_run", json!({ "path": "Plan.example", "draft": true, "steps": [step()] })).await;
    assert_eq!(first["isError"], false, "{first}");
    let (merged, ok) = drafts(workspace, &executable, &["merge", "Plan.example"]).await;
    assert!(ok, "{merged}");
    let after_merge = sha256(&file);

    let second = server.tool("example_run", json!({ "path": "Plan.example", "draft": true, "steps": [step()] })).await;
    assert_eq!(second["isError"], false, "the next draft: {second}");
    assert_eq!(second["structuredContent"]["draft"]["state"], "open", "{second}");
    assert!(second["structuredContent"]["draft"]["version"].is_string(), "{second}");
    assert_eq!(sha256(&file), after_merge, "the file is unchanged until the person merges again");
    let (listed, ok) = drafts(workspace, &executable, &["list"]).await;
    assert!(ok, "{listed}");
    assert_eq!(listed["drafts"][0]["path"], "Plan.example", "{listed}");
    assert_eq!(listed["drafts"][0]["stale"], false, "the new draft forked from the merged file: {listed}");
    drop(server);
    let _ = child.kill().await;
}

/// regressions/issue-draft-over-anothers-file: a kit does not write over a file another program made,
/// as it cannot write back all the file holds. A draft of one keeps to that: the agent's edit is
/// refused there as in the file, and a draft that has edits already (made before the kit was told
/// which file it is of) does not go over the file when the person merges it.
#[tokio::test]
async fn a_draft_does_not_go_over_a_file_the_kit_would_not_write() {
    let (kit, before) = kdm_state_kit();
    let (_kit, executable) = kdm_state_kit();
    let launcher = std::fs::read_to_string(&executable).unwrap();
    std::fs::write(&executable, launcher.replace("KITION_KIT_MOCK_AS=", "KITION_KIT_MOCK_FOREIGN='made elsewhere' KITION_KIT_MOCK_AS=")).unwrap();
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let workspace = dir.path();
    let (path, own) = ("Theirs.example", "Plan.example");
    let file = workspace.join(path);
    let bytes = b"made elsewhere, with content no kit reads";
    std::fs::write(&file, bytes).unwrap();
    std::fs::copy(kit.path().join(own), workspace.join(own)).unwrap();
    let step = || json!({ "command": "text.append", "params": { "text": " and more" } });

    // An edited draft from before.
    let (mut server, mut child) = start(workspace, &before).await;
    let ran = server.tool("example_run", json!({ "path": path, "draft": true, "steps": [step()] })).await;
    assert_eq!(ran["isError"], false, "{ran}");
    drop(server);
    let _ = child.kill().await;
    let (refused, ok) = drafts(workspace, &executable, &["merge", path]).await;
    assert!(!ok, "{refused}");
    assert!(refused["error"]["message"].as_str().unwrap_or_default().contains("another program made this file"), "{refused}");
    assert_eq!(std::fs::read(&file).unwrap(), bytes, "the file is as it was, byte for byte");
    let (listed, _) = drafts(workspace, &executable, &["list"]).await;
    assert_eq!(listed["drafts"][0]["path"], path, "the draft is still there to look at: {listed}");
    let (discarded, ok) = drafts(workspace, &executable, &["discard", path]).await;
    assert!(ok, "{discarded}");

    // A new one takes no edit, as the file takes none.
    let (mut server, mut child) = start(workspace, &executable).await;
    for draft in [false, true] {
        let ran = server.tool("example_run", json!({ "path": path, "draft": draft, "steps": [step()] })).await;
        assert_eq!(ran["isError"], true, "draft {draft}: {ran}");
        assert!(ran.to_string().contains("another program made this file"), "draft {draft}: {ran}");
    }
    // The kit's own files are drafted and merged as before.
    let ran = server.tool("example_run", json!({ "path": own, "draft": true, "steps": [step()] })).await;
    assert_eq!(ran["isError"], false, "{ran}");
    drop(server);
    let _ = child.kill().await;
    let (merged, ok) = drafts(workspace, &executable, &["merge", own]).await;
    assert!(ok, "{merged}");
    assert_eq!(std::fs::read(workspace.join(own)).unwrap(), b"plan and more");
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
}

/// regressions/issue-draft-the-kit-refuses: a kit that drafts files by their KDM state and does not open
/// this one refuses the draft. No copy of the file is made in its place, whose merge would put over the
/// file what the kit would not write there.
#[tokio::test]
async fn a_draft_the_kit_refuses_is_not_made_as_a_copy() {
    let (_kit, executable) = kdm_state_kit();
    let launcher = std::fs::read_to_string(&executable).unwrap();
    std::fs::write(&executable, launcher.replace("KDM_STATE=full", "KDM_STATE=refuse")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    let (mut server, mut child) = start(workspace, &executable).await;
    let step = json!({ "command": "text.append", "params": { "text": " and more" } });
    let ran = server.tool("example_run", json!({ "path": "Plan.example", "draft": true, "steps": [step] })).await;
    assert_eq!(ran["isError"], true, "{ran}");
    assert!(ran.to_string().contains("this file is not drafted"), "the kit's reason is told: {ran}");
    let live = server.tool("example_run", json!({ "path": "Plan.example", "draft": false, "steps": [step] })).await;
    assert_eq!(live["isError"], false, "the file itself is edited as before: {live}");
    drop(server);
    let _ = child.kill().await;
    let (listed, ok) = drafts(workspace, &executable, &["list"]).await;
    assert!(ok, "{listed}");
    assert_eq!(listed["drafts"], json!([]));
}

/// regressions/issue-copy-over-anothers-file: a draft that is a copy of its file has been asked nothing
/// about the file that is there when it is merged. The kit is asked then: not one another program made
/// since, not one that does not open.
#[tokio::test]
async fn a_copy_does_not_go_over_a_file_the_kit_would_not_write() {
    let (_kit, executable) = copying_kit();
    let launcher = std::fs::read_to_string(&executable).unwrap();
    std::fs::write(&executable, launcher.replace("KITION_KIT_MOCK_AS=", "KITION_KIT_MOCK_FOREIGN='made elsewhere' KITION_KIT_MOCK_AS=")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    let file = workspace.join("Plan.example");
    std::fs::write(&file, "plan").unwrap();
    draft_with(workspace, &executable, json!([{ "command": "text.append", "params": { "text": " and more" } }])).await;
    let (listed, _) = drafts(workspace, &executable, &["list"]).await;
    assert_eq!(listed["drafts"][0]["mode"], "file", "{listed}");
    for (theirs, why) in [
        ("made elsewhere, with content no kit reads", "another program made this file"),
        ("SEALED, and nobody knows how", "encrypted in a way this kit does not know"),
    ] {
        std::fs::write(&file, theirs).unwrap();
        let (refused, ok) = drafts(workspace, &executable, &["merge", "Plan.example", "--overwrite"]).await;
        assert!(!ok, "{refused}");
        assert!(refused["error"]["message"].as_str().unwrap_or_default().contains(why), "{refused}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
    }
    // Over a file of the kit's own it goes as before.
    std::fs::write(&file, "another plan").unwrap();
    let (merged, ok) = drafts(workspace, &executable, &["merge", "Plan.example", "--overwrite"]).await;
    assert!(ok, "{merged}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "plan and more");
}

/// regressions/issue-draft-over-anothers-file: a kit that is told nothing of the file a draft is of takes
/// the draft for a document of its own. One whose file is there and cannot be handed to the kit is refused;
/// one whose file is gone still opens, to be read and edited, and is merged over nothing.
#[tokio::test]
async fn a_draft_whose_file_the_kit_cannot_be_given_is_refused() {
    let (_kit, executable) = kdm_state_kit();
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    let file = workspace.join("Plan.example");
    std::fs::write(&file, "plan").unwrap();
    let run = json!({ "path": "Plan.example", "draft": true, "steps": [{ "command": "text.append", "params": { "text": " and more" } }] });
    draft_with(workspace, &executable, run["steps"].clone()).await;
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let (mut server, mut child) = start(workspace, &executable).await;
    let refused = server.tool("example_run", run.clone()).await;
    assert_eq!(refused["isError"], true, "{refused}");
    std::fs::remove_dir(&file).unwrap();
    let ran = server.tool("example_run", run).await;
    assert_eq!(ran["isError"], false, "{ran}");
    drop(server);
    let _ = child.kill().await;
    let (refused, ok) = drafts(workspace, &executable, &["merge", "Plan.example", "--overwrite"]).await;
    assert!(!ok, "{refused}");
    assert!(!file.exists());
}

#[path = "support/binary.rs"]
mod binary;
use binary::mock_binary;

/// A draft that could not fork the file's KDM state keeps a copy of the file, and says why: the
/// kit's error is in `drafts list` (`kdmStateError`) and in the comparison's `diffUnavailable`.
/// The mock kit, standing in for Example, has no `model.export`.
#[tokio::test]
async fn a_file_draft_says_why_it_is_not_a_kdm_state() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let path = "Plan.example";
    let file = workspace.path().join(path);
    std::fs::write(&file, "plan").unwrap_or_else(|err| panic!("{err}"));
    let original = sha256(&file);
    let kits = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let example = kits.path().join("example-ui");
    std::fs::create_dir_all(&example).unwrap_or_else(|err| panic!("{err}"));
    std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/support/example.json"), example.join("kit.json"))
        .unwrap_or_else(|err| panic!("{err}"));
    let launcher = example.join(format!("kition-example{}", std::env::consts::EXE_SUFFIX));
    // The person's `drafts` commands start the kit too: the launcher names what the mock stands in for.
    let manifest = std::fs::read_to_string(example.join("kit.json")).unwrap_or_else(|err| panic!("{err}"));
    let version = serde_json::from_str::<serde_json::Value>(&manifest).unwrap()["version"].as_str().unwrap().to_owned();
    std::fs::write(
        &launcher,
        format!("#!/bin/sh\nKITION_KIT_MOCK_AS=kit.example:example KITION_KIT_MOCK_VERSION={version} exec '{}' \"$@\"\n", mock.display()),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|err| panic!("{err}"));
    let mut command = tokio::process::Command::new(MCP);
    for (key, _) in std::env::vars() {
        if key.starts_with("KITION_KIT_") && key.ends_with("_BINARY") {
            command.env_remove(key);
        }
    }
    let mut child = command
        .arg("--workspace")
        .arg(workspace.path())
        .arg("--kits-dir")
        .arg(kits.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap_or_else(|err| panic!("{err}"));
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        panic!("no pipes");
    };
    let mut server = Server { stdin, lines: BufReader::new(stdout).lines(), next: 0 };
    server.request("initialize", json!({ "protocolVersion": "2025-06-18" })).await;
    let step = json!({ "command": "text.append", "params": { "text": " and more" } });
    let ran = server.tool("example_run", json!({ "path": path, "draft": true, "steps": [step] })).await;
    assert_eq!(ran["isError"], false, "{ran}");
    assert_eq!(sha256(&file), original, "the draft edit wrote the file");
    drop(server);
    let _ = child.kill().await;

    let draft: Value = std::fs::read_dir(workspace.path().join(".kition/data"))
        .into_iter()
        .flatten()
        .flatten()
        .find_map(|entry| std::fs::read_to_string(entry.path().join("drafts/draft.json")).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| panic!("no draft was stored"));
    assert_eq!(draft["mode"], "file", "{draft}");
    let reason = draft["kdmStateError"].as_str().unwrap_or_else(|| panic!("the draft does not say why it is a copy of the file: {draft}"));
    assert!(reason.contains("model.export"), "{reason}");
    let (compared, ok) = drafts(workspace.path(), &launcher, &["compare", path]).await;
    assert!(ok, "{compared}");
    assert!(compared["diff"].is_null(), "{compared}");
    assert!(compared["diffUnavailable"].as_str().is_some_and(|why| why.contains(reason)), "{compared}");
}

async fn start(workspace: &Path, executable: &Path) -> (Server, tokio::process::Child) {
    start_with(workspace, executable, &[]).await
}

/// [`start`] with more arguments for the server.
async fn start_with(workspace: &Path, executable: &Path, arguments: &[&str]) -> (Server, tokio::process::Child) {
    let mut child = tokio::process::Command::new(MCP)
        .arg("--workspace")
        .arg(workspace)
        .arg("--kit")
        .arg(executable)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap_or_else(|err| panic!("{err}"));
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        panic!("no pipes");
    };
    let mut server = Server { stdin, lines: BufReader::new(stdout).lines(), next: 0 };
    server.request("initialize", json!({ "protocolVersion": "2025-06-18" })).await;
    (server, child)
}

/// regressions/issue-draft-of-a-deleted-file: a new file made at the name of a deleted one does not
/// take that one's draft for its own. The draft is the person's to merge or discard, so the new file
/// takes the next free name, as it does when the file is still there, and the answer says why.
#[tokio::test]
async fn a_new_file_does_not_take_the_draft_of_a_deleted_one() {
    let (kit, executable) = kdm_state_kit();
    // The mock makes new files of its own format.
    let mut manifest: Value = serde_json::from_str(include_str!("support/example.json")).unwrap_or_else(|err| panic!("{err}"));
    manifest["creates"][0]["id"] = json!("mock.text");
    manifest["exports"] = json!([{ "id": "example", "extension": "example" }]);
    manifest["agent"]["export"] = json!({ "command": "file.export", "data": "data" });
    std::fs::write(kit.path().join("kit.json"), manifest.to_string()).unwrap_or_else(|err| panic!("{err}"));
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let workspace = dir.path();
    let file = workspace.join("Plan.example");
    std::fs::copy(kit.path().join("Plan.example"), &file).unwrap_or_else(|err| panic!("{err}"));
    let (mut server, _child) = start(workspace, &executable).await;
    let append = |text: &str| json!([{ "command": "text.append", "params": { "text": text } }]);
    let ran = server.tool("example_run", json!({ "path": "Plan.example", "draft": true, "steps": append("DRAFT") })).await;
    assert_eq!(ran["isError"], false, "{ran}");
    std::fs::remove_file(&file).unwrap_or_else(|err| panic!("{err}"));

    for name in ["Plan 2.example", "Plan 3.example"] {
        let made = server.tool("example_create", json!({ "path": "Plan.example" })).await;
        assert_eq!(made["isError"], false, "{made}");
        assert_eq!(made["structuredContent"]["files"][0]["path"], name, "{made}");
        let warnings = made["structuredContent"]["document"]["warnings"].to_string();
        assert!(warnings.contains("a draft of it is still here"), "{made}");
        let read = server.tool("example_inspect", json!({ "path": name, "draft": true })).await;
        assert!(!read.to_string().contains("DRAFT"), "{read}");
    }
    let copied = server.tool("example_export", json!({ "path": "Plan 2.example", "to": "Plan.example" })).await;
    assert_eq!(copied["structuredContent"]["files"][0]["path"], "Plan 4.example", "{copied}");
    assert!(!file.exists(), "nothing was written at the draft's name");

    // The draft is as it was, and once it is gone the name is free again, also in the program that
    // had the deleted file open.
    let (listed, _) = drafts(workspace, &executable, &["list"]).await;
    assert_eq!(listed["drafts"][0]["path"], "Plan.example", "{listed}");
    let (gone, ok) = drafts(workspace, &executable, &["discard", "Plan.example"]).await;
    assert!(ok, "{gone}");
    let made = server.tool("example_create", json!({ "path": "Plan.example" })).await;
    assert_eq!(made["structuredContent"]["files"][0]["path"], "Plan.example", "{made}");
    assert!(made["structuredContent"]["document"].get("warnings").is_none_or(|warnings| *warnings == json!([])), "{made}");
    let basis = made["structuredContent"]["revision"].clone();
    let ran = server.tool("example_run", json!({ "path": "Plan.example", "draft": false, "basis": basis, "steps": append("New") })).await;
    assert_eq!(ran["isError"], false, "{ran}");
    assert_eq!(ran["structuredContent"]["document"]["summary"], "3 characters", "only what the new file was given: {ran}");
}

/// What a live `<prefix>_inspect` answers about the document, without its preview and without
/// object ids, which some kits number per session (a KDM state opened first takes the next ones).
async fn live_state(server: &mut Server, prefix: &str, path: &str) -> Value {
    let answer = server.tool(&format!("{prefix}_inspect"), json!({ "path": path, "preview": false, "draft": false })).await;
    assert_eq!(answer["isError"], false, "{answer}");
    without_ids(answer["structuredContent"].clone())
}

fn without_ids(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(map.into_iter().filter(|(key, _)| key != "id").map(|(key, value)| (key, without_ids(value))).collect()),
        Value::Array(items) => Value::Array(items.into_iter().map(without_ids).collect()),
        other => other,
    }
}

/// KHP A12 to A15: a KDM state draft never stands in for the file. Editing it leaves the file byte
/// for byte, live reads in the same server and after a restart see the file, not the draft, and
/// the draft keeps its edit even when the KDM state opens before the file.
#[tokio::test]
async fn a_kdm_state_draft_never_changes_or_stands_in_for_the_file() {
    let (kit, executable) = kdm_state_kit();
    let kits = [("example", executable, kit.path().join("Plan.example"), json!([{ "command": "text.append", "params": { "text": " updated" } }]))];
    for (prefix, executable, fixture, steps) in kits {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let workspace = dir.path();
        let path = fixture.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let file = workspace.join(&path);
        std::fs::copy(&fixture, &file).unwrap_or_else(|err| panic!("{err}"));
        let original = sha256(&file);

        let (mut server, mut child) = start(workspace, &executable).await;
        let before = live_state(&mut server, prefix, &path).await;
        let ran = server.tool(&format!("{prefix}_run"), json!({ "path": path, "draft": true, "steps": steps })).await;
        assert_eq!(ran["isError"], false, "{prefix}: {ran}");
        assert_eq!(sha256(&file), original, "{prefix}: the draft edit wrote the file");
        assert_eq!(live_state(&mut server, prefix, &path).await, before, "{prefix}: a live read saw the draft");
        drop(server);
        let _ = child.kill().await;
        assert_eq!(sha256(&file), original, "{prefix}: stopping the server wrote the file");

        // A new server opens the draft first, then the file: the file is still the file.
        let (mut server, mut child) = start(workspace, &executable).await;
        let draft = server.tool(&format!("{prefix}_inspect"), json!({ "path": path, "preview": true, "draft": true })).await;
        assert_eq!(draft["isError"], false, "{prefix}: {draft}");
        let live = live_state(&mut server, prefix, &path).await;
        assert_eq!(live, before, "{prefix}: after a restart, a live read saw the draft");
        // What the agent sees of each: the kit's report and its preview, the rendered part the edit
        // is on (a shape added to a slide leaves the deck's report as it was).
        let seen = |answer: &Value| {
            let previews: Vec<&Value> =
                answer["content"].as_array().into_iter().flatten().filter(|item| item["type"] == "image").map(|item| &item["data"]).collect();
            assert!(!previews.is_empty(), "{prefix}: no preview: {answer}");
            let state = without_ids(answer["structuredContent"].clone());
            json!({ "summary": state["summary"], "details": state["details"], "content": state["content"], "previews": previews })
        };
        let live = server.tool(&format!("{prefix}_inspect"), json!({ "path": path, "preview": true, "draft": false })).await;
        assert_ne!(seen(&draft), seen(&live), "{prefix}: the draft lost its edit");
        drop(server);
        let _ = child.kill().await;
        assert_eq!(sha256(&file), original, "{prefix}: the file changed before any merge");

        // A KDM state draft holds the edit as objects too: the person's comparison lists them. A kit
        // whose KDM state does not fork keeps a copy of the file and says why (`kdmStateError`).
        let (listed, ok) = drafts(workspace, &executable, &["list"]).await;
        assert!(ok, "{prefix}: {listed}");
        let stored = &listed["drafts"][0];
        if stored["mode"] == "kdmState" {
            let (compared, ok) = drafts(workspace, &executable, &["compare", &path]).await;
            assert!(ok, "{prefix}: {compared}");
            let objects = |side: &str| compared["diff"][side].as_array().is_some_and(|objects| !objects.is_empty());
            assert!(objects("created") || objects("changed"), "{prefix}: the draft's objects lost the edit: {compared}");
        } else {
            assert!(stored["kdmStateError"].is_string(), "{prefix}: {stored}");
            eprintln!("{prefix}: a copy of the file, not a KDM state: {}", stored["kdmStateError"]);
        }
    }
}

/// `--drafts` with a kit that does not declare drafts (`agent.drafts` false; the mock stands in
/// for Example): such a kit keeps no drafts and offers no draft tools (KHP A12: "a kit that supports
/// drafts says so in its manifest"; A35), and the server chose not to edit files directly, so an
/// edit without `draft` is refused `unsupported` and changes nothing, as is one that asks for a
/// draft; only `draft: false` edits the file itself. No draft is stranded where neither the
/// document nor `drafts list` shows it, and the instructions name the kit. Before, the edit went
/// to a draft that no `plain_draft_ready` could hand to the person.
#[tokio::test]
async fn draft_mode_refuses_edits_of_a_kit_without_drafts() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let path = "Screen.plain";
    let file = workspace.path().join(path);
    std::fs::write(&file, "screen").unwrap_or_else(|err| panic!("{err}"));
    let kits = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let plain = kits.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap_or_else(|err| panic!("{err}"));
    let mut manifest: Value = serde_json::from_str(include_str!("support/example.json")).unwrap_or_else(|err| panic!("{err}"));
    manifest["id"] = json!("kit.plain");
    manifest["formats"][0]["extensions"] = json!(["plain"]);
    manifest["agent"]["prefix"] = json!("plain");
    manifest["agent"]["drafts"] = json!(false);
    manifest["headless"]["executable"] = json!("kition-plain");
    std::fs::write(plain.join("kit.json"), manifest.to_string()).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(manifest["agent"]["drafts"], false, "the fixture is a kit without drafts");
    let launcher = plain.join(format!("kition-plain{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nKITION_KIT_MOCK_AS=kit.plain:plain KITION_KIT_MOCK_VERSION={} exec '{}' \"$@\"\n",
            manifest["version"].as_str().unwrap_or_default(),
            mock.display()
        ),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|err| panic!("{err}"));
    let mut command = tokio::process::Command::new(MCP);
    for (key, _) in std::env::vars() {
        if key.starts_with("KITION_KIT_") && key.ends_with("_BINARY") {
            command.env_remove(key);
        }
    }
    let mut child = command
        .arg("--workspace")
        .arg(workspace.path())
        .arg("--kits-dir")
        .arg(kits.path())
        .arg("--drafts")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap_or_else(|err| panic!("{err}"));
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        panic!("no pipes");
    };
    let mut server = Server { stdin, lines: BufReader::new(stdout).lines(), next: 0 };
    let init = server.request("initialize", json!({ "protocolVersion": "2025-06-18" })).await;
    let instructions = init["result"]["instructions"].as_str().unwrap_or_default().to_owned();
    assert!(!instructions.contains("draft_ready"), "no kit here offers a draft tool: {instructions}");
    assert!(instructions.contains("`plain_*` keep no drafts") && instructions.contains("`draft: false`"), "{instructions}");
    let listed = server.request("tools/list", json!({})).await;
    let names: Vec<&str> = listed["result"]["tools"].as_array().into_iter().flatten().filter_map(|tool| tool["name"].as_str()).collect();
    assert!(!names.iter().any(|name| name.contains("draft")), "{names:?}");

    // An edit without `draft`, and one that asks for a draft: refused, and the file is as it was.
    let step = json!({ "command": "text.append", "params": { "text": " v2" } });
    for arguments in [json!({ "path": path, "steps": [step] }), json!({ "path": path, "draft": true, "steps": [step] })] {
        let refused = server.tool("plain_run", arguments).await;
        assert_eq!(refused["structuredContent"]["error"]["code"], "unsupported", "{refused}");
        let message = refused["structuredContent"]["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("agent.drafts") && message.contains("draft: false"), "{message}");
        assert_eq!(std::fs::read_to_string(&file).unwrap_or_default(), "screen");
    }
    let batch =
        server.tool("plain_batch", json!({ "path": path, "ops": [{ "op": "text.set", "target": "root", "field": "text", "text": "x" }] })).await;
    assert_eq!(batch["structuredContent"]["error"]["code"], "unsupported", "{batch}");
    // Reads need no draft: they read the file.
    let inspected = server.tool("plain_inspect", json!({ "path": path })).await;
    assert_eq!(inspected["isError"], false, "{inspected}");
    // `draft: false` edits the file itself.
    let ran = server.tool("plain_run", json!({ "path": path, "draft": false, "steps": [step] })).await;
    assert_eq!(ran["isError"], false, "{ran}");
    assert_eq!(std::fs::read_to_string(&file).unwrap_or_default(), "screen v2");
    drop(server);
    let _ = child.kill().await;

    // Nothing is stranded in a draft.
    let (drafted, ok) = drafts(workspace.path(), &launcher, &["list"]).await;
    assert!(ok, "{drafted}");
    assert_eq!(drafted["drafts"], json!([]), "{drafted}");
}

/// A kit that keeps comment threads in its KDM state (`KITION_KIT_MOCK_THREADS=<threads>`), whose
/// `.example` files have no place for comments (`collaboration.comments.home`), so the comments
/// part beside the file is their home.
fn commenting_kit(threads: &str) -> (tempfile::TempDir, PathBuf) {
    let mock = mock_binary().expect("build kition-kit-mock first");
    let dir = tempfile::tempdir().unwrap();
    let mut manifest: Value = serde_json::from_str(include_str!("support/example.json")).unwrap();
    manifest["collaboration"] = json!({ "comments": { "home": [".example"] } });
    std::fs::write(dir.path().join("kit.json"), manifest.to_string()).unwrap();
    let executable = dir.path().join("kition-example");
    std::fs::write(
        &executable,
        format!(
            "#!/bin/sh\nKITION_KIT_MOCK_AS=kit.example:example KITION_KIT_MOCK_VERSION=0.1.0 KITION_KIT_MOCK_KDM_STATE=full KITION_KIT_MOCK_THREADS={threads} exec '{}' \"$@\"\n",
            mock.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, executable)
}

/// A comments part (`kition-comments/1`, `home`) with one thread a comment, for `Plan.example`.
fn comments_part(workspace: &Path, bodies: &[&str]) -> Vec<u8> {
    let threads: Vec<Value> = bodies
        .iter()
        .enumerate()
        .map(|(n, body)| {
            json!({ "id": format!("thread:s{n}"), "anchor": { "page": "p1" }, "resolved": false,
                "comments": [{ "id": format!("comment:s{n}"), "author": "u_person", "body": body }] })
        })
        .collect();
    json!({ "format": "kition-comments/1", "role": "home", "file": { "sha256": sha256(&workspace.join("Plan.example")) }, "threads": threads })
        .to_string()
        .into_bytes()
}

/// Commits `part` as the comments part of `Plan.example`, as an editor does (taking the store's
/// writer lock for the write).
fn commit_comments(workspace: &Path, part: &[u8]) {
    let store = kition_document_store::DocumentStore::new(workspace);
    let file_id = store.assign_file_id("Plan.example").unwrap();
    let meta = json!({ "fileId": file_id, "kit": "kit.example", "path": "Plan.example", "fileStamp": "s" });
    let lock = kition_document_store::StoreLock::open(workspace);
    store.write_comments(kition_document_store::Access::of(&lock), &file_id, &meta, part, None).unwrap();
    lock.release();
}

/// The comment bodies of the comments part stored for `Plan.example`.
fn stored_bodies(workspace: &Path) -> Vec<String> {
    let store = kition_document_store::DocumentStore::new(workspace);
    let Some(file_id) = store.file_id("Plan.example").unwrap() else { return Vec::new() };
    let part: Value = match store.read_entry(&file_id).unwrap() {
        Some(entry) => entry.comments.map(|bytes| serde_json::from_slice(&bytes).unwrap()).unwrap_or(Value::Null),
        None => store.read_comments(&file_id).unwrap().map(|bytes| serde_json::from_slice(&bytes).unwrap()).unwrap_or(Value::Null),
    };
    let mut bodies: Vec<String> = part["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|thread| thread["comments"].as_array().cloned().unwrap_or_default())
        .filter_map(|comment| comment["body"].as_str().map(str::to_owned))
        .collect();
    bodies.sort();
    bodies
}

/// The agent drafts `Plan.example` with `steps` (the server runs `--drafts`).
async fn draft_with(workspace: &Path, executable: &Path, steps: Value) {
    let mut child = tokio::process::Command::new(MCP)
        .arg("--workspace")
        .arg(workspace)
        .arg("--kit")
        .arg(executable)
        .arg("--drafts")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap_or_else(|err| panic!("{err}"));
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        panic!("no pipes");
    };
    let mut server = Server { stdin, lines: BufReader::new(stdout).lines(), next: 0 };
    server.request("initialize", json!({ "protocolVersion": "2025-06-18" })).await;
    let ran = server.tool("example_run", json!({ "path": "Plan.example", "draft": true, "steps": steps })).await;
    assert_eq!(ran["isError"], false, "{ran}");
    assert_eq!(ran["structuredContent"]["draft"]["state"], "open", "{ran}");
    assert!(ran["structuredContent"]["draft"]["version"].is_string(), "{ran}");
    drop(server);
    let _ = child.kill().await;
}

fn has_draft(workspace: &Path) -> bool {
    std::fs::read_dir(workspace.join(".kition/data")).into_iter().flatten().flatten().any(|entry| entry.path().join("drafts/draft.json").is_file())
}

/// Merging a KDM-state draft keeps the document's comments beside the merged file as a save does
/// (document-data standard section 5): the comments stored when the draft forked, which the fork
/// brought in, and the ones the agent added in the draft.
#[tokio::test]
async fn merging_a_draft_keeps_its_comments_beside_the_file() {
    let (kit, executable) = commenting_kit("1");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    let _ = &kit;
    commit_comments(workspace, &comments_part(workspace, &["Stored"]));
    draft_with(workspace, &executable, json!([{ "command": "comment.add", "params": { "body": "From the draft" } }])).await;
    assert_eq!(stored_bodies(workspace), vec!["Stored"], "nothing stored changes before the merge");
    let (merged, ok) = drafts(workspace, &executable, &["merge", "Plan.example"]).await;
    assert!(ok, "{merged}");
    assert!(merged.get("warnings").is_none() && merged.get("draftKept").is_none(), "{merged}");
    assert_eq!(stored_bodies(workspace), vec!["From the draft", "Stored"], "the draft's comments are kept beside the file");
    assert!(!has_draft(workspace), "a merged draft closes");
}

/// Comments committed beside the file after the draft forked (a commenter in an editor; the file
/// itself unchanged) are not replaced by the draft's older ones: the merge is `stale`, nothing
/// changes, and the draft stays; merging with overwrite is the person's choice to replace them.
#[tokio::test]
async fn a_merge_does_not_replace_comments_committed_since_the_draft_forked() {
    let (_kit, executable) = commenting_kit("1");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    commit_comments(workspace, &comments_part(workspace, &["Stored"]));
    draft_with(workspace, &executable, json!([{ "command": "text.append", "params": { "text": " more" } }])).await;
    let file = sha256(&workspace.join("Plan.example"));
    commit_comments(workspace, &comments_part(workspace, &["Stored", "Newer"]));
    let (refused, ok) = drafts(workspace, &executable, &["merge", "Plan.example"]).await;
    assert!(!ok, "{refused}");
    assert_eq!(refused["error"]["code"], "stale", "{refused}");
    assert_eq!(stored_bodies(workspace), vec!["Newer", "Stored"], "the newer comments stay");
    assert_eq!(sha256(&workspace.join("Plan.example")), file, "the file stays");
    assert!(has_draft(workspace), "the draft stays");
    assert_eq!(refused["error"]["data"]["changed"], json!(["data"]), "{refused}");
    // Overwriting newer comments names the versions the person reviewed.
    let (blind, ok) = drafts(workspace, &executable, &["merge", "Plan.example", "--overwrite"]).await;
    assert!(!ok, "an overwrite of changed comments that names no reviewed versions: {blind}");
    assert_eq!(blind["error"]["code"], "stale", "{blind}");
    assert_eq!(stored_bodies(workspace), vec!["Newer", "Stored"]);
    let (compared, ok) = drafts(workspace, &executable, &["compare", "Plan.example"]).await;
    assert!(ok, "{compared}");
    assert_eq!((compared["stale"].clone(), compared["changed"].clone()), (json!(true), json!(["data"])), "{compared}");
    let (file_version, data_version) =
        (compared["versions"]["file"].as_str().unwrap_or_default(), compared["versions"]["data"].as_str().unwrap_or_default());
    let (merged, ok) =
        drafts(workspace, &executable, &["merge", "Plan.example", "--overwrite", "--file-version", file_version, "--data-version", data_version])
            .await;
    assert!(ok, "{merged}");
    assert_eq!(stored_bodies(workspace), vec!["Stored"], "overwrite: the draft's comments replace them");
}

/// Comments committed while a merge runs (after it checked the draft, before it writes the file) are
/// found before anything is written: the merge is `stale`, the file and the newer comments stay as
/// they are, and so does the draft.
#[tokio::test]
async fn a_merge_writes_nothing_when_comments_are_committed_while_it_runs() {
    let (bin, executable) = commenting_kit("1");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    commit_comments(workspace, &comments_part(workspace, &["Stored"]));
    draft_with(workspace, &executable, json!([{ "command": "text.append", "params": { "text": " more" } }])).await;
    // The command starts the kit once to read its manifest, and the merge starts it again after its
    // check: the second start waits until the test lets it go on.
    let (read, waiting, go) = (bin.path().join("read"), bin.path().join("waiting"), bin.path().join("go"));
    let slow = bin.path().join("kition-example-slow");
    let script = format!(
        "#!/bin/sh\nif [ -e '{read}' ]; then touch '{waiting}'; while [ ! -e '{go}' ]; do sleep 0.02; done; fi\ntouch '{read}'\nexec '{kit}' \"$@\"\n",
        read = read.display(),
        waiting = waiting.display(),
        go = go.display(),
        kit = executable.display()
    );
    std::fs::write(&slow, script).unwrap();
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
    let between = async {
        while !waiting.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        commit_comments(workspace, &comments_part(workspace, &["Stored", "Meanwhile"]));
        std::fs::write(&go, "").unwrap();
    };
    let ((merged, ok), ()) = tokio::join!(drafts(workspace, &slow, &["merge", "Plan.example"]), between);
    assert!(!ok, "{merged}");
    assert_eq!(merged["error"]["code"], "stale", "{merged}");
    assert_eq!(merged["error"]["data"]["changed"], json!(["data"]), "{merged}");
    assert_eq!(std::fs::read_to_string(workspace.join("Plan.example")).unwrap(), "plan", "the file stays");
    assert_eq!(stored_bodies(workspace), vec!["Meanwhile", "Stored"]);
    assert!(has_draft(workspace), "the draft stays");
}

/// The comparison says what changed since the fork, the file and the comments apart, with the
/// versions it was made against; an overwrite names those, and is refused as `stale` again when
/// the comments moved after the comparison (the server never takes the generation of the moment of
/// the merge as the one reviewed).
#[tokio::test]
async fn an_overwrite_replaces_only_what_the_person_reviewed() {
    let (_kit, executable) = commenting_kit("1");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    commit_comments(workspace, &comments_part(workspace, &["Stored"]));
    draft_with(workspace, &executable, json!([{ "command": "text.append", "params": { "text": " more" } }])).await;
    std::fs::write(workspace.join("Plan.example"), "plan, edited").unwrap();
    commit_comments(workspace, &comments_part(workspace, &["Stored", "Newer"]));
    let (listed, _) = drafts(workspace, &executable, &["list"]).await;
    assert_eq!(listed["drafts"][0]["changed"], json!(["file", "data"]), "{listed}");
    let (compared, ok) = drafts(workspace, &executable, &["compare", "Plan.example"]).await;
    assert!(ok, "{compared}");
    assert_eq!(compared["changed"], json!(["file", "data"]), "{compared}");
    assert_eq!(compared["versions"]["file"], json!(sha256(&workspace.join("Plan.example"))), "{compared}");
    let reviewed =
        (compared["versions"]["file"].as_str().unwrap_or_default().to_owned(), compared["versions"]["data"].as_str().unwrap_or_default().to_owned());
    assert_ne!(reviewed.1, "none", "{compared}");
    let (refused, ok) = drafts(workspace, &executable, &["merge", "Plan.example"]).await;
    assert!(!ok);
    assert_eq!(refused["error"]["data"]["changed"], json!(["file", "data"]), "{refused}");
    assert_eq!(refused["error"]["data"]["versions"], compared["versions"], "{refused}");
    // The comments move again after the comparison: the overwrite naming the reviewed versions is
    // refused, and nothing changes.
    commit_comments(workspace, &comments_part(workspace, &["Stored", "Newer", "Newest"]));
    let overwrite = ["merge", "Plan.example", "--overwrite", "--file-version", reviewed.0.as_str(), "--data-version", reviewed.1.as_str()];
    let (again, ok) = drafts(workspace, &executable, &overwrite).await;
    assert!(!ok, "{again}");
    assert_eq!(again["error"]["code"], "stale", "{again}");
    assert_eq!(stored_bodies(workspace), vec!["Newer", "Newest", "Stored"]);
    assert_eq!(std::fs::read_to_string(workspace.join("Plan.example")).unwrap(), "plan, edited", "the file stays");
    assert!(has_draft(workspace));
}

/// A merge and a discard that name a version a list or a comparison answered are refused as `stale`
/// when the draft is of another version as they check it, and the draft stays.
#[tokio::test]
async fn a_draft_is_merged_or_discarded_by_the_version_that_was_seen() {
    let (_kit, executable) = commenting_kit("1");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    let edit = |text: &'static str| json!([{ "command": "text.append", "params": { "text": text } }]);
    draft_with(workspace, &executable, edit(" more")).await;
    let (listed, _) = drafts(workspace, &executable, &["list"]).await;
    let seen = listed["drafts"][0]["version"].as_str().unwrap_or_else(|| panic!("no version: {listed}")).to_owned();
    draft_with(workspace, &executable, edit(" and more")).await;
    for command in ["merge", "discard"] {
        let (refused, ok) = drafts(workspace, &executable, &[command, "Plan.example", "--draft-version", &seen]).await;
        assert!(!ok, "{command}: {refused}");
        assert_eq!((&refused["error"]["code"], &refused["error"]["data"]["changed"]), (&json!("stale"), &json!(["draft"])), "{command}: {refused}");
        assert!(has_draft(workspace), "{command}: the edited draft stays");
    }
    assert_eq!(std::fs::read_to_string(workspace.join("Plan.example")).unwrap(), "plan", "the file stays");
    let (listed, _) = drafts(workspace, &executable, &["list"]).await;
    let seen = listed["drafts"][0]["version"].as_str().unwrap_or_default().to_owned();
    let (discarded, ok) = drafts(workspace, &executable, &["discard", "Plan.example", "--draft-version", &seen]).await;
    assert!(ok, "{discarded}");
    assert_eq!(discarded, json!({ "path": "Plan.example", "discarded": true }));
    assert!(!has_draft(workspace));
}

/// regressions/issue-draft-changed-as-it-merges: a draft made anew, with the same edit of the same file, is
/// another one than the draft that was seen, though what it holds is the same byte for byte.
#[tokio::test]
async fn a_draft_made_anew_is_not_the_one_that_was_seen() {
    let (_kit, executable) = copying_kit();
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    let edit = || json!([{ "command": "text.append", "params": { "text": " more" } }]);
    let copy = || std::fs::read(draft_folder(workspace).join("draft.example")).unwrap();
    draft_with(workspace, &executable, edit()).await;
    let first = copy();
    let (compared, _) = drafts(workspace, &executable, &["compare", "Plan.example"]).await;
    let seen = compared["version"].as_str().unwrap_or_else(|| panic!("no version: {compared}")).to_owned();
    let (discarded, ok) = drafts(workspace, &executable, &["discard", "Plan.example", "--draft-version", &seen]).await;
    assert!(ok, "{discarded}");
    draft_with(workspace, &executable, edit()).await;
    assert_eq!(copy(), first, "both hold the same");
    for command in ["merge", "discard"] {
        let (refused, ok) = drafts(workspace, &executable, &[command, "Plan.example", "--draft-version", &seen]).await;
        assert!(!ok, "{command}: {refused}");
        assert_eq!(refused["error"]["data"]["changed"], json!(["draft"]), "{command}: {refused}");
        assert!(has_draft(workspace), "{command}: the new draft stays");
    }
    assert_eq!(std::fs::read_to_string(workspace.join("Plan.example")).unwrap(), "plan", "the file stays");
}

/// regressions/issue-draft-changed-as-it-merges: a merge writes the draft it checked. What the agent stores
/// after the check stays in the draft, for the person to look at. Both a state and a copy of the file.
#[tokio::test]
async fn a_merge_writes_the_draft_it_checked() {
    for (bin, executable) in [kdm_state_kit(), copying_kit()] {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        let file = workspace.join("Plan.example");
        std::fs::write(&file, "plan").unwrap();
        let edit = |text: &str| json!([{ "command": "text.append", "params": { "text": text } }]);
        draft_with(workspace, &executable, edit(" seen")).await;
        // Over a file that changed, the kit is asked for that file after the check: as it starts for that, the
        // agent edits the draft.
        std::fs::write(&file, "another plan").unwrap();
        let (compared, ok) = drafts(workspace, &executable, &["compare", "Plan.example"]).await;
        assert!(ok, "{compared}");
        let of = |member: &Value| member.as_str().unwrap_or_else(|| panic!("{compared}")).to_owned();
        let (seen, theirs, data) = (of(&compared["version"]), of(&compared["versions"]["file"]), of(&compared["versions"]["data"]));
        let (slow, waiting, go) = starting_slowly(bin.path(), &executable);
        let between = async {
            while !waiting.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            draft_with(workspace, &executable, edit(" and not seen")).await;
            std::fs::write(&go, "").unwrap();
            std::future::pending::<()>().await;
        };
        let merge = ["merge", "Plan.example", "--draft-version", &seen, "--overwrite", "--file-version", &theirs, "--data-version", &data];
        // A merge that ends before the kit starts again ends the wait too, and fails below.
        let (merged, ok) = tokio::select! { merged = drafts(workspace, &slow, &merge) => merged, () = between => unreachable!() };
        let mode = &compared["mode"];
        assert!(ok, "{mode}: {merged}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "plan seen", "{mode}: the draft that was compared");
        assert_eq!(merged["draftKept"], true, "{mode}: {merged}");
        assert!(merged["warnings"].to_string().contains("changed while it was merged"), "{mode}: {merged}");
        let (listed, _) = drafts(workspace, &executable, &["list"]).await;
        assert_ne!(listed["drafts"][0]["version"], compared["version"], "{mode}: {listed}");
        // What is refused for sure does not wait for an edit under way.
        std::fs::write(&file, "a third plan").unwrap();
        let store = kition_document_store::DocumentStore::new(workspace);
        let editing = store.lock_drafts(&store.file_id("Plan.example").unwrap().unwrap()).unwrap();
        let (refused, ok) = drafts(workspace, &executable, &["merge", "Plan.example"]).await;
        drop(editing);
        assert!(!ok, "{mode}: {refused}");
        assert_eq!(refused["error"]["code"], "stale", "{mode}: {refused}");
        let (merged, ok) = drafts(workspace, &executable, &["merge", "Plan.example", "--overwrite"]).await;
        assert!(ok, "{mode}: {merged}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "plan seen and not seen", "{mode}: the later edit was kept");
    }
}

/// The kit `executable` whose second start waits: the command starts it once to read its manifest, and a merge
/// again after its check. Its launcher, the file that is there while it waits, and the one that lets it go on.
fn starting_slowly(bin: &Path, executable: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let (read, waiting, go) = (bin.join("read"), bin.join("waiting"), bin.join("go"));
    let slow = bin.join("kition-example-slow");
    let script = format!(
        "#!/bin/sh\nif [ -e '{read}' ]; then touch '{waiting}'; n=0; while [ ! -e '{go}' ] && [ $n -lt 1500 ]; do sleep 0.02; n=$((n+1)); done; fi\ntouch '{read}'\nexec '{kit}' \"$@\"\n",
        read = read.display(),
        waiting = waiting.display(),
        go = go.display(),
        kit = executable.display()
    );
    std::fs::write(&slow, script).unwrap();
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
    (slow, waiting, go)
}

/// A draft whose fork could not read the stored comments (they did not read then) never writes
/// comments over them, with or without overwrite: the file is merged and the draft kept.
#[tokio::test]
async fn a_draft_that_did_not_read_the_data_never_writes_over_it() {
    let (_kit, executable) = commenting_kit("1");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    commit_comments(workspace, &comments_part(workspace, &["Stored"]));
    let store = kition_document_store::DocumentStore::new(workspace);
    let file_id = store.file_id("Plan.example").unwrap().unwrap();
    let manifest = workspace.join(".kition/data").join(&file_id).join("meta.json");
    let good = std::fs::read(&manifest).unwrap();
    std::fs::write(&manifest, b"{ torn").unwrap();
    draft_with(workspace, &executable, json!([{ "command": "comment.add", "params": { "body": "From the draft" } }])).await;
    std::fs::write(&manifest, &good).unwrap();
    let (listed, _) = drafts(workspace, &executable, &["list"]).await;
    assert_eq!(listed["drafts"][0]["dataRead"], "unknown", "{listed}");
    let (merged, ok) = drafts(workspace, &executable, &["merge", "Plan.example"]).await;
    assert!(ok, "{merged}");
    assert_eq!(merged["draftKept"], true, "{merged}");
    assert_eq!(stored_bodies(workspace), vec!["Stored"]);
    let (compared, ok) = drafts(workspace, &executable, &["compare", "Plan.example"]).await;
    assert!(ok, "{compared}");
    let (file_version, data_version) =
        (compared["versions"]["file"].as_str().unwrap_or_default(), compared["versions"]["data"].as_str().unwrap_or_default());
    let (overwritten, ok) =
        drafts(workspace, &executable, &["merge", "Plan.example", "--overwrite", "--file-version", file_version, "--data-version", data_version])
            .await;
    assert!(ok, "{overwritten}");
    assert_eq!(overwritten["draftKept"], true, "{overwritten}");
    assert_eq!(stored_bodies(workspace), vec!["Stored"], "comments nobody read are not written over");
    assert!(has_draft(workspace));
}

/// When the draft's comments cannot be kept during a merge (here the kit's `comment.list` fails),
/// the file is merged but the draft, which may hold the only copy of those comments, is kept, and
/// the answer says so (document-data standard D18).
#[tokio::test]
async fn a_merge_whose_comments_were_not_kept_keeps_the_draft() {
    let (_kit, executable) = commenting_kit("1");
    let (_failing, failing) = commenting_kit("fail-list");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    draft_with(workspace, &executable, json!([{ "command": "comment.add", "params": { "body": "Only in the draft" } }])).await;
    let (merged, ok) = drafts(workspace, &failing, &["merge", "Plan.example"]).await;
    assert!(ok, "{merged}");
    assert_eq!(merged["merged"], true, "{merged}");
    assert_eq!(merged["draftKept"], true, "{merged}");
    let warnings = merged["warnings"].as_array().cloned().unwrap_or_default();
    assert!(warnings.iter().any(|warning| warning.as_str().is_some_and(|text| text.contains("Plan.example"))), "{merged}");
    assert!(has_draft(workspace), "the draft is not discarded");
    assert_eq!(stored_bodies(workspace), Vec::<String>::new(), "nothing was stored");
}

/// A [`commenting_kit`] whose KDM state does not fork (`model.open` is refused), so its drafts are
/// copies of the file.
fn copying_kit() -> (tempfile::TempDir, PathBuf) {
    let (dir, executable) = commenting_kit("1");
    let launcher = std::fs::read_to_string(&executable).unwrap();
    std::fs::write(&executable, launcher.replace("KITION_KIT_MOCK_KDM_STATE=full", "KITION_KIT_MOCK_KDM_STATE=export")).unwrap();
    (dir, executable)
}

/// The folder of the one draft in `workspace`.
fn draft_folder(workspace: &Path) -> PathBuf {
    let store = kition_document_store::DocumentStore::new(workspace);
    workspace.join(".kition/data").join(store.file_id("Plan.example").unwrap().expect("the file has an id")).join("drafts")
}

/// A draft that is a copy of a file whose format has no place for comments keeps its comments beside
/// the copy (`drafts/comments.json`): the kit that held them ended, and the next one still has them;
/// the merge, by a third, says they were not kept beside the file and keeps the draft.
#[tokio::test]
async fn a_copy_drafts_comments_outlive_the_kit_that_held_them() {
    let (_kit, executable) = copying_kit();
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    draft_with(workspace, &executable, json!([{ "command": "comment.add", "params": { "body": "First" } }])).await;
    draft_with(workspace, &executable, json!([{ "command": "comment.add", "params": { "body": "Second" } }])).await;
    let folder = draft_folder(workspace);
    let meta: Value = serde_json::from_slice(&std::fs::read(folder.join("draft.json")).unwrap()).unwrap();
    assert_eq!(meta["mode"], "file", "{meta}");
    let part: Value = serde_json::from_slice(&std::fs::read(folder.join("comments.json")).expect("the draft's comments are stored")).unwrap();
    assert_eq!(part["format"], "kition-comments/1", "{part}");
    let mut bodies: Vec<&str> = part["threads"].as_array().unwrap().iter().filter_map(|thread| thread["comments"][0]["body"].as_str()).collect();
    bodies.sort_unstable();
    assert_eq!(bodies, ["First", "Second"], "{part}");

    let (merged, ok) = drafts(workspace, &executable, &["merge", "Plan.example"]).await;
    assert!(ok, "{merged}");
    assert_eq!(merged["merged"], true, "{merged}");
    assert_eq!(merged["draftKept"], true, "the draft holds the only copy of its comments: {merged}");
    let warnings = merged["warnings"].as_array().cloned().unwrap_or_default();
    assert!(warnings.iter().any(|warning| warning.as_str().is_some_and(|text| text.contains("comments"))), "{merged}");
    assert!(folder.join("comments.json").is_file(), "the draft keeps them");
}

/// [`start`] with a kit that is stopped after a second without a call.
async fn start_idling(workspace: &Path, executable: &Path) -> (Server, tokio::process::Child) {
    start_with(workspace, executable, &["--idle-timeout-secs", "1"]).await
}

/// The bodies of the comments stored beside the draft's copy.
fn copy_bodies(workspace: &Path) -> Vec<String> {
    let part: Value =
        serde_json::from_slice(&std::fs::read(draft_folder(workspace).join("comments.json")).expect("the draft's comments are stored")).unwrap();
    let mut bodies: Vec<String> =
        part["threads"].as_array().unwrap().iter().filter_map(|thread| thread["comments"][0]["body"].as_str().map(str::to_owned)).collect();
    bodies.sort_unstable();
    bodies
}

/// The kit that held a copy's comments was stopped as idle while the server went on: the next edit
/// opens the copy with its comments again, so it neither loses nor deletes them.
#[tokio::test]
async fn a_copy_drafts_comments_outlive_an_idle_stop_of_their_kit() {
    let (_kit, executable) = copying_kit();
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    let (mut server, _child) = start_idling(workspace, &executable).await;
    for (step, bodies) in [
        (json!({ "command": "comment.add", "params": { "body": "First" } }), vec!["First"]),
        (json!({ "command": "text.append", "params": { "text": " more" } }), vec!["First"]),
        (json!({ "command": "comment.add", "params": { "body": "Second" } }), vec!["First", "Second"]),
    ] {
        let ran = server.tool("example_run", json!({ "path": "Plan.example", "draft": true, "steps": [step] })).await;
        assert_ne!(ran["isError"], true, "{ran}");
        assert_eq!(copy_bodies(workspace), bodies, "{ran}");
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    }
    assert_eq!(copy_bodies(workspace), ["First", "Second"], "kept as the kit stopped");
}

/// Comments of a copy that could not be stored are said to the agent, are not dropped by a later
/// call that fails, and are stored once they can be.
#[tokio::test]
async fn a_failed_run_does_not_drop_comments_that_were_not_stored() {
    let (kit, _) = copying_kit();
    let failing = kit.path().join("failing");
    let executable = kit.path().join("kition-example");
    let launcher = std::fs::read_to_string(&executable).unwrap();
    let mode = format!("KITION_KIT_MOCK_THREADS='fail-list:{}'", failing.display());
    std::fs::write(&executable, launcher.replace("KITION_KIT_MOCK_THREADS=1", &mode)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    let (mut server, _child) = start(workspace, &executable).await;
    let comment = |body: &str| json!({ "command": "comment.add", "params": { "body": body } });
    let run = |steps: Value| json!({ "path": "Plan.example", "draft": true, "steps": steps });

    std::fs::write(&failing, "").unwrap();
    let ran = server.tool("example_run", run(json!([comment("First")]))).await;
    assert_eq!(ran["isError"], false, "{ran}");
    let warnings = ran["structuredContent"]["document"]["warnings"].to_string();
    assert!(warnings.contains("not stored yet"), "{ran}");

    let broken = json!({ "command": "no.such.command", "params": {} });
    let failed = server.tool("example_run", run(json!([comment("Second"), broken]))).await;
    assert_eq!(failed["isError"], true, "{failed}");
    assert_eq!(failed["structuredContent"]["completed"].as_array().map(Vec::len), Some(1), "said to stay: {failed}");
    assert!(failed.to_string().contains("could not be rolled back"), "{failed}");

    // Stored before the next call runs, which is then taken back whole.
    std::fs::remove_file(&failing).unwrap();
    let failed = server.tool("example_run", run(json!([comment("Third"), broken]))).await;
    assert_eq!(failed["structuredContent"]["rolledBack"].as_array().map(Vec::len), Some(1), "{failed}");
    assert_eq!(copy_bodies(workspace), ["First", "Second"]);
}

/// Two sessions work on one draft. One that holds an older document of it neither stores it over the
/// newer draft when its kit stops as idle, nor edits it: its next edit goes on from the newer one.
#[tokio::test]
async fn an_older_session_never_stores_over_a_newer_draft() {
    let (_kit, executable) = kdm_state_kit();
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    let edit = |text: &str| json!({ "path": "Plan.example", "draft": true, "steps": [{ "command": "text.append", "params": { "text": text } }] });
    let holds = |texts: &[&str]| {
        let draft = String::from_utf8_lossy(&std::fs::read(draft_folder(workspace).join("draft.kdm")).unwrap()).into_owned();
        for text in texts {
            assert!(draft.contains(text), "{text} is in the stored draft: {draft}");
        }
    };
    let (mut older, _older) = start_idling(workspace, &executable).await;
    let (mut newer, _newer) = start(workspace, &executable).await;
    for (server, text) in [(&mut older, " one"), (&mut newer, " two")] {
        let ran = server.tool("example_run", edit(text)).await;
        assert_ne!(ran["isError"], true, "{ran}");
    }
    holds(&[" one two"]);
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    holds(&[" one two"]);
    // The newer session holds the draft open; the older one opened it again and edits it.
    let ran = older.tool("example_run", edit(" three")).await;
    assert_ne!(ran["isError"], true, "{ran}");
    holds(&[" one two three"]);
    let ran = newer.tool("example_run", edit(" four")).await;
    assert_ne!(ran["isError"], true, "{ran}");
    holds(&[" one two three four"]);
}

/// The files of the draft in `workspace`, by name, with when each was written.
fn draft_files(workspace: &Path) -> std::collections::BTreeMap<String, (Vec<u8>, std::time::SystemTime)> {
    std::fs::read_dir(draft_folder(workspace))
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| {
            let written = entry.metadata().unwrap().modified().unwrap();
            (entry.file_name().to_string_lossy().into_owned(), (std::fs::read(entry.path()).unwrap(), written))
        })
        .collect()
}

/// A draft's state is `{ state, version }` (KHP A12), read with `<prefix>_inspect` and changed by
/// nothing but the agent's edits and its ready and reopen: the version is another one after an edit
/// and the same one after a read, after ready and reopen, after a failed run, once the kit was
/// stopped as idle and started again, and in another process, for a fork of the KDM state and for a
/// copy of the file alike. The person's `drafts` commands name the same two members.
#[tokio::test]
async fn a_drafts_state_is_read_without_changing_it() {
    for (mode, (_kit, executable)) in [("kdmState", kdm_state_kit()), ("file", copying_kit())] {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
        let args = |more: Value| {
            let mut args = json!({ "path": "Plan.example", "draft": true });
            args.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
            args
        };
        let append = |text: &str| args(json!({ "steps": [{ "command": "text.append", "params": { "text": text } }] }));
        let state = |state: &str, version: &Value| json!({ "state": state, "version": version });
        let (mut server, _child) = start_idling(workspace, &executable).await;

        let ran = server.tool("example_run", append(" one")).await;
        assert_eq!(ran["structuredContent"]["draft"]["state"], "open", "{mode}: {ran}");
        assert!(ran["structuredContent"]["document"].get("draft").is_none(), "{mode}: an answer says it once: {ran}");
        let first = ran["structuredContent"]["draft"]["version"].clone();
        assert!(first.as_str().is_some_and(|version| !version.is_empty()), "{mode}: {ran}");

        // Every tool that works on the draft answers it, and none of the reads changes the draft.
        let before = draft_files(workspace);
        assert_eq!(serde_json::from_slice::<Value>(&before["draft.json"].0).unwrap()["mode"], mode);
        for tool in ["inspect", "inspect", "check", "query"] {
            let read = server.tool(&format!("example_{tool}"), args(json!({}))).await;
            assert_eq!(read["structuredContent"]["draft"], state("open", &first), "{mode} {tool}: {read}");
        }
        assert_eq!(draft_files(workspace), before, "{mode}: reading the draft leaves its files");

        let moved = |tool: &str, state: &str| (format!("example_{tool}"), json!({ "path": "Plan.example", "state": state, "version": first }));
        for (tool, expected) in [moved("draft_ready", "ready"), moved("draft_reopen", "open"), moved("draft_ready", "ready")] {
            let answer = server.tool(&tool, json!({ "path": "Plan.example" })).await;
            assert_eq!(answer["structuredContent"], expected, "{mode} {tool}: {answer}");
            let read = server.tool("example_inspect", args(json!({}))).await;
            assert_eq!(read["structuredContent"]["draft"], state(expected["state"].as_str().unwrap(), &first), "{mode} after {tool}: {read}");
        }

        // The kit is stopped as idle, and the next read starts it again.
        let before = draft_files(workspace);
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        let read = server.tool("example_inspect", args(json!({}))).await;
        assert_eq!(read["structuredContent"]["draft"], state("ready", &first), "{mode} after an idle stop: {read}");
        if mode == "file" {
            assert_eq!(draft_files(workspace), before, "{mode}: a copy with nothing to save is not written again");
        }

        // A failed run changes nothing, the state included.
        let failed = args(json!({ "steps": [{ "command": "text.append", "params": { "text": " no" } }, { "command": "no.such" }] }));
        let failed = server.tool("example_run", failed).await;
        assert_eq!(failed["isError"], true, "{mode}: {failed}");
        let read = server.tool("example_inspect", args(json!({}))).await;
        assert_eq!(read["structuredContent"]["draft"], state("ready", &first), "{mode} after a failed run: {read}");

        // An edit of a ready draft opens it, with another version.
        let ran = server.tool("example_run", append(" two")).await;
        let second = ran["structuredContent"]["draft"]["version"].clone();
        assert!(second.is_string() && second != first, "{mode}: {ran}");
        assert_eq!(ran["structuredContent"]["draft"]["state"], "open", "{mode}: {ran}");
        let read = server.tool("example_inspect", args(json!({}))).await;
        assert_eq!(read["structuredContent"]["draft"], state("open", &second), "{mode}: {read}");
        let ready = server.tool("example_draft_ready", json!({ "path": "Plan.example" })).await;
        assert_eq!(ready["structuredContent"]["version"], second, "{mode}: {ready}");

        // Without `draft`, the file is read, which has no such state.
        let file = server.tool("example_inspect", json!({ "path": "Plan.example" })).await;
        assert!(file["structuredContent"].get("draft").is_none(), "{mode}: {file}");

        // Another process, and the person's commands, name the same draft.
        let (mut other, _other) = start(workspace, &executable).await;
        let read = other.tool("example_inspect", args(json!({}))).await;
        assert_eq!(read["structuredContent"]["draft"], state("ready", &second), "{mode} in another process: {read}");
        let (listed, _) = drafts(workspace, &executable, &["list"]).await;
        let (compared, _) = drafts(workspace, &executable, &["compare", "Plan.example"]).await;
        for named in [&listed["drafts"][0], &compared] {
            assert_eq!((&named["state"], &named["version"]), (&json!("ready"), &second), "{mode}: {named}");
        }
    }
}

/// Stored comments of a copy that do not read are not written over: the draft does not open for the
/// agent, and the merge keeps it.
#[tokio::test]
async fn a_copy_drafts_comments_that_do_not_read_are_left_as_they_are() {
    let (_kit, executable) = copying_kit();
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    draft_with(workspace, &executable, json!([{ "command": "comment.add", "params": { "body": "First" } }])).await;
    let stored = draft_folder(workspace).join("comments.json");
    std::fs::write(&stored, "torn").unwrap();
    let (mut server, mut child) = start(workspace, &executable).await;
    let step = json!({ "command": "comment.add", "params": { "body": "Second" } });
    let ran = server.tool("example_run", json!({ "path": "Plan.example", "draft": true, "steps": [step] })).await;
    assert_eq!(ran["isError"], true, "{ran}");
    assert!(ran.to_string().contains("comments"), "{ran}");
    drop(server);
    let _ = child.kill().await;
    assert_eq!(std::fs::read_to_string(&stored).unwrap(), "torn");
    let (merged, ok) = drafts(workspace, &executable, &["merge", "Plan.example"]).await;
    assert!(ok, "{merged}");
    assert_eq!(merged["draftKept"], true, "{merged}");
    assert_eq!(std::fs::read_to_string(&stored).unwrap(), "torn");
}

/// A merge that keeps its draft (here its folder cannot be removed) answers the versions it left,
/// as a comparison names them (`versions: { file, data }`): the next comparison, whose changes since
/// the fork are the merge's own, answers the same versions; once another writer commits, they differ.
#[tokio::test]
async fn a_kept_merge_answers_the_versions_it_left() {
    let (_kit, executable) = commenting_kit("1");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
    commit_comments(workspace, &comments_part(workspace, &["Stored"]));
    draft_with(workspace, &executable, json!([{ "command": "comment.add", "params": { "body": "From the draft" } }])).await;
    let store = kition_document_store::DocumentStore::new(workspace);
    let drafts_dir = store.drafts_dir(&store.file_id("Plan.example").unwrap().unwrap()).unwrap();
    std::fs::set_permissions(&drafts_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let (merged, ok) = drafts(workspace, &executable, &["merge", "Plan.example"]).await;
    std::fs::set_permissions(&drafts_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(ok, "{merged}");
    assert_eq!(merged["draftKept"], true, "{merged}");
    assert_eq!(stored_bodies(workspace), vec!["From the draft", "Stored"], "the merge committed the draft's comments");
    assert_eq!(merged["versions"]["file"], json!(sha256(&workspace.join("Plan.example"))), "{merged}");
    assert!(merged["versions"]["data"].as_str().is_some_and(|data| data != "none"), "{merged}");
    let (compared, ok) = drafts(workspace, &executable, &["compare", "Plan.example"]).await;
    assert!(ok, "{compared}");
    assert_eq!(compared["changed"], json!(["data"]), "the merge's commit of the comments: {compared}");
    assert_eq!(compared["versions"], merged["versions"], "the changes are the merge's own");
    commit_comments(workspace, &comments_part(workspace, &["Another"]));
    let (again, ok) = drafts(workspace, &executable, &["compare", "Plan.example"]).await;
    assert!(ok, "{again}");
    assert_ne!(again["versions"]["data"], merged["versions"]["data"], "another writer's commit since the merge");
}

/// Another process makes the first draft of a file while a session is making it: the session goes
/// on from that draft, and what it holds stays.
#[tokio::test]
async fn a_first_draft_made_meanwhile_is_not_replaced() {
    for (kit, content) in [(kdm_state_kit as fn() -> _, "draft.kdm"), (copying_kit, "draft.example")] {
        let (_kit, executable) = kit();
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        std::fs::write(workspace.join("Plan.example"), "plan").unwrap();
        let edit = |text: &str| json!([{ "command": "text.append", "params": { "text": text } }]);
        draft_with(workspace, &executable, edit(" one")).await;
        // The draft of the other process, put aside until the session has seen that there is none.
        let (folder, aside) = (draft_folder(workspace), workspace.join("aside"));
        std::fs::rename(&folder, &aside).unwrap();
        let store = kition_document_store::DocumentStore::new(workspace);
        let other = store.lock_drafts(&store.file_id("Plan.example").unwrap().unwrap()).unwrap();
        let (mut session, _session) = start(workspace, &executable).await;
        let running = session.tool("example_run", json!({ "path": "Plan.example", "draft": true, "steps": edit(" two") }));
        let release = async {
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            assert!(!folder.join("draft.json").exists(), "{content}: the session waits for the lock");
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::rename(&aside, &folder).unwrap();
            drop(other);
        };
        let (ran, ()) = tokio::join!(running, release);
        assert_ne!(ran["isError"], true, "{content}: {ran}");
        let draft = String::from_utf8_lossy(&std::fs::read(folder.join(content)).unwrap()).into_owned();
        assert!(draft.contains(" one") && draft.contains(" two"), "{content}: {draft}");
    }
}
