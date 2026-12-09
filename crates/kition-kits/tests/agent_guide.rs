// Copied from kition-sdk crates/kition-kits/tests/agent_guide.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A kit's guide for models (`agent/guide.md`, KHP K17) reaches an agent that uses the kit through
//! `kition-kits-mcp`: its start section (between `<!-- agent-start -->` and `<!-- /agent-start -->`)
//! is in the `initialize` instructions, which the agent reads before it plans, and the guide and
//! check catalogue are the resources `khp://kits/<id>/agent/guide.md` and
//! `khp://kits/<id>/agent/checks.json` (K20). Both for an installed kit (a kits folder, as the
//! store's version folders are) and for a development build whose `kit.json` is in its kit
//! repository (`KITION_KIT_<KIT>_BINARY`), with the kit's tools or the unified ones.
//!
//! The mock kit stands in for Kition Example (`KITION_KIT_MOCK_AS`); it is built with the
//! workspace (`cargo build -p kition-kit-mock`), and when it is missing locally the test says so
//! and passes. CI requires it. The kit's launcher is a shell script, so these tests run on Unix.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

#[path = "support/binary.rs"]
mod binary;
use binary::mock_binary;

fn support(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/support").join(name)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// Writes the Example kit's `kit.json` into `folder`, its guide (and, with `checks`, its check
/// catalogue) at `agent/` beside it, and a `kition-example` launcher of the mock at `executable`.
fn example_kit(folder: &Path, executable: &Path, mock: &Path, checks: bool) {
    std::fs::create_dir_all(folder.join("agent")).unwrap_or_else(|err| panic!("{err}"));
    std::fs::copy(support("example.json"), folder.join("kit.json")).unwrap_or_else(|err| panic!("{err}"));
    std::fs::copy(support("example-agent/guide.md"), folder.join("agent/guide.md")).unwrap_or_else(|err| panic!("{err}"));
    if checks {
        std::fs::copy(support("example-agent/checks.json"), folder.join("agent/checks.json")).unwrap_or_else(|err| panic!("{err}"));
    }
    std::fs::create_dir_all(executable.parent().unwrap_or(folder)).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(executable, format!("#!/bin/sh\nexec '{}' \"$@\"\n", mock.display())).unwrap_or_else(|err| panic!("{err}"));
    std::fs::set_permissions(executable, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|err| panic!("{err}"));
}

struct Server {
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Server {
    /// `kition-kits-mcp` on `workspace` with `args`, and `env` set; no other kit is named.
    fn start(workspace: &Path, args: &[&str], env: &[(&str, &Path)]) -> Self {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_kition-kits-mcp"));
        for (key, _) in std::env::vars() {
            if key.starts_with("KITION_KIT_") && key.ends_with("_BINARY") {
                command.env_remove(key);
            }
        }
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command
            .arg("--workspace")
            .arg(workspace)
            .args(args)
            .env("KITION_KIT_MOCK_AS", "kit.example:example")
            .env("KITION_KIT_MOCK_VERSION", "0.1.0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap_or_else(|err| panic!("{err}"));
        let stdin = child.stdin.take().unwrap_or_else(|| panic!("stdin"));
        let stdout = child.stdout.take().unwrap_or_else(|| panic!("stdout"));
        Self { _child: child, stdin, lines: BufReader::new(stdout).lines(), next: 0 }
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let message = json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params });
        self.stdin.write_all(format!("{message}\n").as_bytes()).await.unwrap_or_else(|err| panic!("{err}"));
        let line = tokio::time::timeout(std::time::Duration::from_secs(30), self.lines.next_line())
            .await
            .unwrap_or_else(|_| panic!("{method} timed out"))
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("the server closed its output"));
        let answer: Value = serde_json::from_str(&line).unwrap_or_else(|err| panic!("{err}: {line}"));
        assert_eq!(answer["id"], self.next, "{answer}");
        answer
    }

    async fn instructions(&mut self) -> String {
        let init = self
            .request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }))
            .await;
        init["result"]["instructions"].as_str().unwrap_or_else(|| panic!("no instructions: {init}")).to_owned()
    }

    /// The `khp://` resources `resources/list` lists, as `(uri, mimeType)`.
    async fn kit_resources(&mut self) -> Vec<(String, String)> {
        let listed = self.request("resources/list", json!({})).await;
        listed["result"]["resources"]
            .as_array()
            .unwrap_or_else(|| panic!("{listed}"))
            .iter()
            .filter(|resource| resource["uri"].as_str().is_some_and(|uri| uri.starts_with("khp://")))
            .map(|resource| (resource["uri"].as_str().unwrap_or_default().to_owned(), resource["mimeType"].as_str().unwrap_or_default().to_owned()))
            .collect()
    }
}

/// The guide's start section, exactly as the fixture has it between its markers.
const START: &str = "## Start here\n\nMake a new example document with `example_create`, then write its text in one `example_run` call:\n`{ \"command\": \"text.append\", \"params\": { \"text\": \"...\" } }`. Call `example_check` before you finish.";

#[tokio::test]
async fn an_installed_kits_guide_starts_the_instructions_and_is_served_with_its_checks() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let kits = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let folder = kits.path().join("example");
    example_kit(&folder, &folder.join("kition-example"), &mock, true);
    let mut server = Server::start(workspace.path(), &["--kits-dir", &kits.path().to_string_lossy()], &[]);

    let instructions = server.instructions().await;
    assert!(!instructions.contains("kit recipe"), "no recipe reaches the agent: {instructions}");
    assert!(
        instructions.contains("For a new file, call `<kit>_create` and pass the `revision` it answers as `basis` to `<kit>_run`."),
        "{instructions}"
    );
    assert!(instructions.contains("its full guide is the resource `khp://kits/<id>/agent/guide.md`"), "{instructions}");
    let section = format!(
        "\n\n# How to start with each kit\n\n## Example kit (`example_*` tools)\n\n{START}\n\nThe kit's full guide is the resource `khp://kits/kit.example/agent/guide.md`."
    );
    assert!(instructions.ends_with(&section), "the start section ends the instructions under the kit's heading: {instructions}");
    assert!(!instructions.contains("Everything after the start section"), "only the start section: {instructions}");

    assert_eq!(
        server.kit_resources().await,
        [
            ("khp://kits/kit.example/kit.json".to_owned(), "application/json".to_owned()),
            ("khp://kits/kit.example/agent/guide.md".to_owned(), "text/markdown".to_owned()),
            ("khp://kits/kit.example/agent/checks.json".to_owned(), "application/json".to_owned()),
        ]
    );
    for (uri, file, mime) in [
        ("khp://kits/kit.example/agent/guide.md", "agent/guide.md", "text/markdown"),
        ("khp://kits/kit.example/agent/checks.json", "agent/checks.json", "application/json"),
        ("khp://kits/kit.example/kit.json", "kit.json", "application/json"),
    ] {
        let answer = server.request("resources/read", json!({ "uri": uri })).await;
        assert_eq!(answer["result"]["contents"], json!([{ "uri": uri, "mimeType": mime, "text": read(&folder.join(file)) }]), "{answer}");
    }
    for uri in ["khp://kits/kit.example/agent/other.md", "khp://kits/kit.nothing/agent/guide.md", "khp://kits/kit.example"] {
        let answer = server.request("resources/read", json!({ "uri": uri })).await;
        assert_eq!(answer["error"]["code"], -32002, "{uri}: {answer}");
    }
}

/// A development build given by `KITION_KIT_EXAMPLE_BINARY` takes the guide beside the `kit.json`
/// of its kit repository; with `--unified` the heading says what the kit's tool names are here.
#[tokio::test]
async fn a_development_builds_guide_comes_from_its_repository_with_the_unified_names() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let repository = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let executable = repository.path().join("target/release/kition-example");
    example_kit(repository.path(), &executable, &mock, false);
    let mut server = Server::start(workspace.path(), &["--unified"], &[("KITION_KIT_EXAMPLE_BINARY", &executable)]);

    let instructions = server.instructions().await;
    let section = format!(
        "\n\n# How to start with each kit\n\n## Example kit (.example files)\n\nThe `example_<action>` tools named here are `kit_<action>` on this server, routed by the file's extension (`example_run` is `kit_run`, `example_check` is `kit_check`).\n\n{START}\n\nThe kit's full guide is the resource `khp://kits/kit.example/agent/guide.md`."
    );
    assert!(instructions.ends_with(&section), "{instructions}");
    assert_eq!(
        server.kit_resources().await,
        [
            ("khp://kits/kit.example/kit.json".to_owned(), "application/json".to_owned()),
            ("khp://kits/kit.example/agent/guide.md".to_owned(), "text/markdown".to_owned()),
        ],
        "a kit without a check catalogue serves none"
    );
    let missing = server.request("resources/read", json!({ "uri": "khp://kits/kit.example/agent/checks.json" })).await;
    assert_eq!(missing["error"]["code"], -32002, "{missing}");
}
