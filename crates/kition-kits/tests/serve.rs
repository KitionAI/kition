// Copied from kition-sdk crates/kition-kits/tests/serve.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `kition-kits serve` as a host in any language uses it: one process, newline-delimited JSON-RPC
//! on its standard input and output, files named by workspace paths. The kit behind it is the mock
//! kit standing in for Kition Example, installed in a kits folder as an SDK bundle installs kits.
//!
//! The mock kit executable is built with the workspace (`cargo build -p kition-kit-mock`); when
//! it is missing locally, the test says so and passes. CI requires it.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

const SERVE: &str = env!("CARGO_BIN_EXE_kition-kits");
const SCHEMA: &str = include_str!("../../../contracts/kit/kits-service.schema.json");

/// Validates `value` against `$defs/<def>` of the Kits Service API schema.
fn check(def: &str, value: &Value) {
    let mut schema: Value = serde_json::from_str(SCHEMA).unwrap();
    assert!(schema["$defs"].get(def).is_some(), "no $defs/{def}");
    schema["$ref"] = json!(format!("#/$defs/{def}"));
    let validator = jsonschema::validator_for(&schema).unwrap();
    let errors: Vec<String> = validator.iter_errors(value).map(|error| format!("{error} at {}", error.instance_path())).collect();
    assert!(errors.is_empty(), "{def}: {value}\n{}", errors.join("\n"));
}

#[path = "support/binary.rs"]
mod binary;
use binary::mock_binary;

/// A kits folder with the example kit's manifest and, as its executable, the mock kit.
fn kits_dir(dir: &Path, mock: &Path) -> PathBuf {
    kits_dir_with(dir, mock, "")
}

/// [`kits_dir`] with `env` (`NAME=value ...`) set for the mock kit.
fn kits_dir_with(dir: &Path, mock: &Path, env: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let kit = dir.join("kits/example");
    std::fs::create_dir_all(&kit).unwrap();
    let manifest = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/support/example.json")).unwrap();
    std::fs::write(kit.join("kit.json"), &manifest).unwrap();
    // The mock reports the manifest's version, as the executable of the package it serves (H11).
    let version = serde_json::from_str::<serde_json::Value>(&manifest).unwrap()["version"].as_str().unwrap().to_owned();
    let executable = kit.join("kition-example");
    std::fs::write(
        &executable,
        format!(
            "#!/bin/sh\n{env} KITION_KIT_MOCK_AS=kit.example:example:example KITION_KIT_MOCK_VERSION={version} exec '{}' \"$@\"\n",
            mock.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir.join("kits")
}

struct Service {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Lines<BufReader<ChildStdout>>,
    next: i64,
}

impl Service {
    fn start(workspace: &Path, kits: &Path) -> Self {
        Self::start_with(workspace, kits, &[])
    }

    /// [`Self::start`] with `env` set for the service.
    fn start_with(workspace: &Path, kits: &Path, env: &[(&str, &str)]) -> Self {
        let mut child = tokio::process::Command::new(SERVE)
            .envs(env.iter().copied())
            .args(["serve", "--workspace"])
            .arg(workspace)
            .arg("--kits-dir")
            .arg(kits)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        Self { child, stdin, stdout, next: 0 }
    }

    /// Sends one request, as a line, and answers its id.
    async fn send(&mut self, method: &str, params: Value) -> i64 {
        self.next += 1;
        let line = format!("{}\n", json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params }));
        self.stdin.as_mut().unwrap().write_all(line.as_bytes()).await.unwrap();
        self.next
    }

    /// The next answer on the stream, whichever request it is of.
    async fn answer(&mut self) -> Value {
        let answer = tokio::time::timeout(Duration::from_secs(30), self.stdout.next_line()).await.unwrap().unwrap().unwrap();
        serde_json::from_str(&answer).unwrap()
    }

    /// One request and its answer.
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        let id = self.send(method, params).await;
        let answer = self.answer().await;
        assert_eq!(answer["id"], id, "{answer}");
        match answer.get("error") {
            Some(error) => Err(error.clone()),
            None => Ok(answer["result"].clone()),
        }
    }
}

#[tokio::test]
async fn a_host_opens_edits_and_saves_by_path_and_hears_of_conflicts() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("work");
    std::fs::create_dir_all(workspace.join("art")).unwrap();
    std::fs::write(workspace.join("art/Note.example"), "hello").unwrap();
    let mut service = Service::start(&workspace, &kits_dir(dir.path(), &mock));

    let initialized = service.call("kits.initialize", json!({ "client": { "name": "test", "version": "0" } })).await.unwrap();
    check("initializeResult", &initialized);
    assert_eq!(initialized["serviceVersion"], 1);
    assert_eq!(initialized["protocolVersion"], 1);
    let example = initialized["kits"].as_array().unwrap().iter().find(|kit| kit["id"] == "kit.example").cloned().unwrap();
    assert_eq!(example["installed"], true, "{initialized}");

    let opened = service.call("documents.open", json!({ "path": "art/Note.example" })).await.unwrap();
    check("document", &opened);
    assert_eq!(
        (opened["kitId"].as_str(), opened["path"].as_str(), opened["dirty"].as_bool()),
        (Some("kit.example"), Some("art/Note.example"), Some(false))
    );
    let document = json!({ "kit": "kit.example", "documentId": opened["documentId"] });

    // The host's own change on the person's behalf, then a save through the kit's files.*.
    let append = |text: &str, origin: &str| json!({ "kit": "kit.example", "documentId": opened["documentId"], "command": "text.append", "params": { "text": text }, "origin": origin });
    let executed = service.call("command.execute", append(" world", "system")).await.unwrap();
    check("executeResult", &executed);
    assert_eq!(executed["changed"], true);
    assert_eq!(executed["document"]["dirty"], true);
    let saved = service.call("documents.save", document.clone()).await.unwrap();
    assert_eq!(saved["dirty"], false);
    assert_eq!(std::fs::read_to_string(workspace.join("art/Note.example")).unwrap(), "hello world");

    // Someone else changes the file: the next save is a conflict, and their change stays.
    tokio::time::sleep(Duration::from_millis(20)).await;
    std::fs::write(workspace.join("art/Note.example"), "theirs").unwrap();
    service.call("command.execute", append("!", "user")).await.unwrap();
    let conflict = service.call("documents.save", document.clone()).await.unwrap_err();
    assert_eq!((conflict["code"].as_i64(), conflict["data"]["reason"].as_str()), (Some(-32015), Some("file_conflict")), "{conflict}");
    check("error", &conflict);
    assert_eq!(std::fs::read_to_string(workspace.join("art/Note.example")).unwrap(), "theirs");
    // The document says it is in conflict; reloading takes the file.
    let current = service.call("documents.get", document.clone()).await.unwrap();
    assert_eq!((current["conflict"].as_bool(), current["dirty"].as_bool()), (Some(true), Some(true)), "{current}");
    let reloaded = service.call("documents.reload", document.clone()).await.unwrap();
    check("document", &reloaded);
    assert_eq!((reloaded["conflict"].as_bool(), reloaded["dirty"].as_bool()), (Some(false), Some(false)), "{reloaded}");
    // A change outside the kits, told to the service, puts a dirty document in conflict at once.
    service.call("command.execute", append("?", "user")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    std::fs::write(workspace.join("art/Note.example"), "theirs again").unwrap();
    service.call("documents.changedOnDisk", json!({ "path": "art/Note.example" })).await.unwrap();
    let told = service.call("documents.get", document.clone()).await.unwrap();
    assert_eq!(told["conflict"], true, "{told}");
    service.call("documents.reload", document.clone()).await.unwrap();

    // Nothing outside the workspace or hidden; a new document never replaces a file.
    for path in ["../escape.example", ".kition/drafts/a.example"] {
        let refused = service.call("documents.open", json!({ "path": path })).await.unwrap_err();
        assert_eq!(refused["data"]["reason"], "file_not_allowed", "{path}: {refused}");
        check("error", &refused);
    }
    let created = service.call("documents.create", json!({ "path": "art/Note.example" })).await.unwrap();
    assert_eq!(created["path"], "art/Note 2.example");
    assert!(workspace.join("art/Note 2.example").is_file());

    let preview =
        service.call("documents.preview", json!({ "kit": "kit.example", "documentId": created["documentId"], "maxSize": 64 })).await.unwrap();
    check("previewResult", &preview);
    let commands = service.call("command.list", json!({ "kit": "kit.example", "documentId": created["documentId"] })).await.unwrap();
    check("commandsListResult", &commands);
    assert!(commands["commands"].as_array().unwrap().iter().any(|command| command["id"] == "text.append"));
    let unknown = service.call("documents.open", json!({ "path": "art/a.unknown" })).await.unwrap_err();
    assert_eq!(unknown["data"]["reason"], "invalid_path", "{unknown}");
    check("error", &unknown);
    let missing = service.call("no.such.method", json!({})).await.unwrap_err();
    assert_eq!(missing["code"], -32601);
    // Every method the schema lists is served (it may refuse these parameters, never the method).
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    for method in schema["methods"].as_object().unwrap().keys() {
        if let Err(error) = service.call(method, json!({})).await {
            assert_ne!(error["code"], -32601, "{method} is in the schema but not served");
        }
    }

    // Closing standard input ends the service and its kits.
    drop(service.stdin.take());
    let status = tokio::time::timeout(Duration::from_secs(15), service.child.wait()).await.unwrap().unwrap();
    assert!(status.success(), "{status}");
}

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

/// regressions/issue-serve-tool-calls-at-once: an agent tool call on a document is answered, and calls on
/// two documents run at once. The service took the document's turn for the request and once more for the
/// call in it, which waited for the first without end; and each call was a request of one shared
/// connection under one id, so the next one was refused (`request id is already in flight`) meanwhile.
#[tokio::test]
async fn a_host_calls_agent_tools_on_two_documents_at_once() {
    let mock = mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let (workspace, told) = (dir.path().join("work"), dir.path().join("wait"));
    std::fs::create_dir_all(&workspace).unwrap();
    for name in ["a.example", "b.example"] {
        std::fs::write(workspace.join(name), "hello").unwrap();
    }
    let kits = kits_dir_with(dir.path(), &mock, &format!("KITION_KIT_MOCK_WAITS='{}'", told.display()));
    let mut service = Service::start(&workspace, &kits);
    // The kit holds the save: opening the other document runs a command too (`comment.list`).
    std::fs::write(&told, "file.save").unwrap();
    let steps = json!([{ "command": "text.append", "params": { "text": " one" } }]);
    let slow = service.send("tools.call", json!({ "name": "example_run", "arguments": { "path": "a.example", "steps": steps } })).await;
    holds(&told).await;
    let read = service.call("tools.call", json!({ "name": "example_inspect", "arguments": { "path": "b.example" } })).await.unwrap();
    assert_ne!(read["isError"], true, "{read}");
    std::fs::remove_file(&told).unwrap();
    let answer = service.answer().await;
    assert_eq!(answer["id"], slow, "{answer}");
    assert_ne!(answer["result"]["isError"], true, "{answer}");
    assert_eq!(std::fs::read_to_string(workspace.join("a.example")).unwrap(), "hello one");
}

/// regressions/issue-serve-tool-calls-at-once: a second write to a document waits until the first has
/// ended, while another document is written. The first is the person's save and the second an agent's
/// edit, which reach the kit on connections of their own: without the turn the edit would be answered
/// before the save, and be in the saved file.
#[tokio::test]
async fn a_second_write_to_a_document_waits_for_the_first_and_another_document_does_not() {
    let mock = mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let (workspace, told) = (dir.path().join("work"), dir.path().join("wait"));
    std::fs::create_dir_all(&workspace).unwrap();
    for name in ["a.example", "b.example"] {
        std::fs::write(workspace.join(name), "hello").unwrap();
    }
    let kits = kits_dir_with(dir.path(), &mock, &format!("KITION_KIT_MOCK_WAITS='{}'", told.display()));
    let mut service = Service::start(&workspace, &kits);
    let first = service.call("documents.open", json!({ "path": "a.example" })).await.unwrap();
    let other = service.call("documents.open", json!({ "path": "b.example" })).await.unwrap();
    let append = |document: &Value, text: &str, origin: &str| json!({ "kit": "kit.example", "documentId": document["documentId"], "command": "text.append", "params": { "text": text }, "origin": origin });
    service.call("command.execute", append(&first, " one", "user")).await.unwrap();

    std::fs::write(&told, "file.save").unwrap();
    let document = json!({ "kit": "kit.example", "documentId": first["documentId"] });
    let saving = service.send("documents.save", document.clone()).await;
    holds(&told).await;
    let editing = service.send("command.execute", append(&first, " two", "agent")).await;
    // Answered next, though it was asked last.
    let edited = service.call("command.execute", append(&other, "!", "agent")).await.unwrap();
    assert_eq!(edited["document"]["dirty"], true, "{edited}");
    std::fs::remove_file(&told).unwrap();

    let saved = service.answer().await;
    assert_eq!((saved["id"].as_i64(), saved["result"]["dirty"].as_bool()), (Some(saving), Some(false)), "{saved}");
    let edited = service.answer().await;
    assert_eq!((edited["id"].as_i64(), edited["result"]["document"]["dirty"].as_bool()), (Some(editing), Some(true)), "{edited}");
    assert_eq!(std::fs::read_to_string(workspace.join("a.example")).unwrap(), "hello one");
    service.call("documents.save", document).await.unwrap();
    assert_eq!(std::fs::read_to_string(workspace.join("a.example")).unwrap(), "hello one two");
}

/// regressions/issue-serve-answer-order: the document's next call begins once the answer of the one before it is in
/// line for the host. Its turn ended with the call: an edit asked for after a save could be answered before it, and
/// a host that read the save's `dirty: false` last dropped the edit. The host here reads nothing for a while, so no
/// answer has a place in line, and the file tells whether the calls after the save went on.
#[tokio::test]
async fn a_call_on_a_document_begins_once_the_answer_before_it_is_in_line() {
    let mock = mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("work");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("a.example"), "hello").unwrap();
    let mut service = Service::start(&workspace, &kits_dir(dir.path(), &mock));
    let opened = service.call("documents.open", json!({ "path": "a.example" })).await.unwrap();
    let document = json!({ "kit": "kit.example", "documentId": opened["documentId"] });
    let append =
        |text: &str| json!({ "kit": "kit.example", "documentId": opened["documentId"], "command": "text.append", "params": { "text": text } });
    service.call("command.execute", append(" one")).await.unwrap();

    let written = async |name: &str, text: &str| {
        for _ in 0..2000 {
            if std::fs::read_to_string(workspace.join(name)).is_ok_and(|found| found == text) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{name} was not written in 20 seconds");
    };
    // More than the pipe holds and the answers in line are (128): each answer names its method.
    for _ in 0..400 {
        service.send(&"x".repeat(1 << 13), json!({})).await;
    }
    // Asked after them and done: they have been answered as far as they can be.
    service.send("documents.create", json!({ "path": "after.example" })).await;
    written("after.example", "").await;

    let saving = service.send("documents.save", document.clone()).await;
    let editing = service.send("command.execute", append(" two")).await;
    let again = service.send("documents.save", document).await;
    written("a.example", "hello one").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let now = std::fs::read_to_string(workspace.join("a.example")).unwrap();
    assert_eq!(now, "hello one", "the edit and the save after it began before the first save's answer was in line");

    let mut answered = Vec::new();
    while answered.len() < 3 {
        let answer = service.answer().await;
        let id = answer["id"].as_i64().unwrap();
        if id >= saving {
            let result = &answer["result"];
            answered.push((id, result["dirty"].as_bool().or(result["document"]["dirty"].as_bool())));
        }
    }
    assert_eq!(answered, [(saving, Some(false)), (editing, Some(true)), (again, Some(false))]);
    assert_eq!(std::fs::read_to_string(workspace.join("a.example")).unwrap(), "hello one two");
}

/// regressions/issue-serve-unread-answers: a host that ends the service's input and does not read its
/// answers any more loses no unsaved work. The last answer was written without end, and what the kits
/// held is saved only after it.
#[tokio::test]
async fn a_host_that_reads_no_answers_loses_no_unsaved_work() {
    let mock = mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("work");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("a.example"), "hello").unwrap();
    let mut service = Service::start(&workspace, &kits_dir(dir.path(), &mock));
    let opened = service.call("documents.open", json!({ "path": "a.example" })).await.unwrap();
    let append = json!({ "kit": "kit.example", "documentId": opened["documentId"], "command": "text.append", "params": { "text": " world" } });
    service.call("command.execute", append).await.unwrap();
    // Its answer names the method, and is longer than a pipe holds.
    service.send(&"x".repeat(1 << 20), json!({})).await;
    drop(service.stdin.take());
    let status = tokio::time::timeout(Duration::from_secs(60), service.child.wait()).await.expect("the service waits for a host that reads nothing");
    assert!(status.unwrap().success());
    assert_eq!(std::fs::read_to_string(workspace.join("a.example")).unwrap(), "hello world");
}

/// The service answers on the default thread stack: a debug build run from a shell, with no
/// `RUST_MIN_STACK`, must not overflow while it handles a request.
#[tokio::test]
async fn the_service_answers_on_the_default_thread_stack() {
    let dir = tempfile::tempdir().unwrap();
    let kits = dir.path().join("kits");
    std::fs::create_dir_all(&kits).unwrap();
    let mut child = tokio::process::Command::new(SERVE)
        .args(["serve", "--workspace"])
        .arg(dir.path())
        .arg("--kits-dir")
        .arg(&kits)
        .env_remove("RUST_MIN_STACK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let stdin = child.stdin.take();
    let stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut service = Service { child, stdin, stdout, next: 0 };
    let initialized = service.call("kits.initialize", json!({ "client": { "name": "test", "version": "0" } })).await.unwrap();
    assert_eq!(initialized["kits"], json!([]));
    assert_eq!(service.call("kits.ping", json!({})).await.unwrap(), json!({}));
}

/// `template.new`: a host makes a new document from a template by path; the kit (named, since the
/// mock's template format is not in its manifest) writes it, a template with attachments comes
/// back as a package, and a file that exists or a template the kit refuses writes nothing.
#[tokio::test]
async fn a_host_makes_a_document_from_a_template() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("work");
    std::fs::create_dir_all(workspace.join("templates")).unwrap();
    std::fs::write(workspace.join("templates/lease.mocktpl"), "Terms\nMACRO\nEnd").unwrap();
    std::fs::write(workspace.join("taken.example"), "someone else's").unwrap();
    let mut service = Service::start(&workspace, &kits_dir_with(dir.path(), &mock, "KITION_KIT_MOCK_TEMPLATES=1"));
    service.call("kits.initialize", json!({ "client": { "name": "test", "version": "0" } })).await.unwrap();

    let params =
        json!({ "template": "templates/lease.mocktpl", "path": "contracts-flat.example", "kit": "kit.example", "properties": { "title": "Flat 4" } });
    check("templateNewParams", &params);
    let made = service.call("template.new", params).await.unwrap();
    check("templateNewResult", &made);
    assert_eq!((made["name"].as_str(), made["format"].as_str()), (Some("contracts-flat.example"), Some("example")), "{made}");
    assert_eq!(made["lossy"][0]["code"], "macros_dropped", "{made}");
    assert_eq!(std::fs::read_to_string(workspace.join("contracts-flat.example")).unwrap(), "Terms\nEnd");

    let refused = service
        .call("template.new", json!({ "template": "templates/lease.mocktpl", "path": "taken.example", "kit": "kit.example" }))
        .await
        .unwrap_err();
    check("error", &refused);
    assert_eq!(refused["data"]["reason"], "invalid_path", "{refused}");
    assert_eq!(std::fs::read_to_string(workspace.join("taken.example")).unwrap(), "someone else's");
    std::fs::write(workspace.join("templates/notes.txt"), "not the kit's").unwrap();
    let refused =
        service.call("template.new", json!({ "template": "templates/notes.txt", "path": "one.example", "kit": "kit.example" })).await.unwrap_err();
    check("error", &refused);
    assert_eq!(refused["data"]["reason"], "template_unsupported", "{refused}");
    // The service's own code, apart from kit_unavailable (-32050) and call_timeout (-32051).
    assert_eq!(refused["code"], -32053, "{refused}");
    let refused = service.call("template.new", json!({ "template": "templates/lease.mocktpl", "path": "two.example" })).await.unwrap_err();
    assert_eq!(refused["data"]["reason"], "invalid_path", "no kit opens a .mocktpl unless named: {refused}");
    assert!(!workspace.join("one.example").exists() && !workspace.join("two.example").exists());
}

/// `template.new` settles the new document into the workspace (KitTemplates 1.0 TA2, TA4, TA7;
/// kit-assets 9.4): the attachments the kit packed go to `.kition/objects/`, one the store held
/// already is neither copied nor missing, and the new file is the plain document.
#[tokio::test]
async fn template_new_puts_the_attachments_into_the_workspace_store() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    use kition_package::{Object, PackRequest, pack};
    let hash = |bytes: &[u8]| {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(bytes))
    };
    let dir = tempfile::tempdir().unwrap();
    let workspace = std::fs::canonicalize(dir.path()).unwrap().join("work");
    std::fs::create_dir_all(workspace.join("templates")).unwrap();
    let (logo, photo, absent) = (hash(b"logo"), hash(b"photo"), "e".repeat(64));
    let stored = |hash: &str| workspace.join(".kition/objects/sha256").join(&hash[..2]).join(hash);
    // The workspace holds the photo already.
    std::fs::create_dir_all(stored(&photo).parent().unwrap()).unwrap();
    std::fs::write(stored(&photo), b"photo").unwrap();
    let body = format!("Head kition-asset:{logo} kition-asset:{photo} kition-asset:{absent}");
    let object = |bytes: &[u8]| Object { bytes: bytes.to_vec(), mime: "image/png".into() };
    let (logo_object, photo_object) = (object(b"logo"), object(b"photo"));
    let template = pack(&PackRequest {
        kit: "kit.example",
        file_name: "head.mocktpl",
        document: body.as_bytes(),
        comments: None,
        objects: vec![(&logo, &logo_object), (&photo, &photo_object)],
    })
    .unwrap();
    std::fs::write(workspace.join("templates/head.mocktpl"), template).unwrap();
    let mut service = Service::start(&workspace, &kits_dir_with(dir.path(), &mock, "KITION_KIT_MOCK_TEMPLATES=1"));
    service.call("kits.initialize", json!({ "client": { "name": "test", "version": "0" } })).await.unwrap();
    let made =
        service.call("template.new", json!({ "template": "templates/head.mocktpl", "path": "letter.example", "kit": "kit.example" })).await.unwrap();
    check("templateNewResult", &made);
    let assets =
        |what: &str| made["assets"][what].as_array().unwrap().iter().map(|asset| asset["asset"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(assets("copied"), vec![format!("kition-asset:{logo}")], "the photo the store held is not copied: {made}");
    assert_eq!(assets("missing"), vec![format!("kition-asset:{absent}")], "{made}");
    assert_eq!(std::fs::read_to_string(workspace.join("letter.example")).unwrap(), body, "the plain document");
    assert_eq!(std::fs::read(stored(&logo)).unwrap(), b"logo", "the logo is put into the store");
}

/// `template.new` for a kit that does not list the feature `template.instantiate` (host rule H19):
/// the service does not send the request and answers `template_unsupported` under its own code;
/// nothing is written.
#[tokio::test]
async fn a_kit_without_the_template_feature_is_not_asked() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("work");
    std::fs::create_dir_all(workspace.join("templates")).unwrap();
    std::fs::write(workspace.join("templates/lease.mocktpl"), "Terms\nEnd").unwrap();
    let mut service = Service::start(&workspace, &kits_dir(dir.path(), &mock));
    service.call("kits.initialize", json!({ "client": { "name": "test", "version": "0" } })).await.unwrap();
    let refused = service
        .call("template.new", json!({ "template": "templates/lease.mocktpl", "path": "new.example", "kit": "kit.example" }))
        .await
        .unwrap_err();
    check("error", &refused);
    assert_eq!((refused["code"].as_i64(), refused["data"]["reason"].as_str()), (Some(-32053), Some("template_unsupported")), "{refused}");
    assert!(refused["data"]["detail"].as_str().is_some_and(|detail| detail.contains("template.instantiate")), "{refused}");
    assert!(!workspace.join("new.example").exists());
}

#[test]
fn a_fonts_folder_that_is_not_there_is_refused_at_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let serve = |fonts: &Path| {
        let mut command = std::process::Command::new(SERVE);
        command.args(["serve", "--workspace"]).arg(dir.path()).arg("--kits-dir").arg(dir.path()).arg("--fonts").arg(fonts);
        command.stdin(Stdio::null()).output().unwrap()
    };
    let refused = serve(&dir.path().join("nowhere"));
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--fonts must name a folder"), "{refused:?}");
    let served = serve(dir.path());
    assert_eq!(served.status.code(), Some(0), "{served:?}");
}

/// `regressions/issue-open-with-a-password`: a host gives an encrypted file's password with
/// `documents.open`, on standard input, or for every file in the service's environment. The refusals
/// tell a missing password, a wrong one and a damaged file apart, and hold none.
#[tokio::test]
async fn a_host_gives_the_password_of_an_encrypted_file() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("work");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("a.example"), "LOCKED tiger\nthe plan").unwrap();
    std::fs::write(workspace.join("torn.example"), "LOCKED tiger\nTORN").unwrap();
    let kits = kits_dir(dir.path(), &mock);
    let mut service = Service::start(&workspace, &kits);
    for (path, password, code, reason) in [
        ("a.example", None, -32024, "password_required"),
        ("a.example", Some("lion"), -32025, "password_incorrect"),
        ("torn.example", Some("tiger"), -32012, "unsupported_format"),
        // Not remembered: what does not open the file is asked for again.
        ("a.example", None, -32024, "password_required"),
    ] {
        let mut params = json!({ "path": path });
        if let Some(password) = password {
            params["password"] = json!(password);
        }
        check("openParams", &params);
        let refused = service.call("documents.open", params).await.unwrap_err();
        check("error", &refused);
        assert_eq!((refused["code"].as_i64(), refused["data"]["reason"].as_str()), (Some(code), Some(reason)), "{refused}");
        assert!(!refused.to_string().contains("tiger") && !refused.to_string().contains("lion"), "{refused}");
    }
    let malformed = service.call("documents.open", json!({ "path": "a.example", "password": 1234 })).await.unwrap_err();
    assert!(!malformed.to_string().contains("1234"), "{malformed}");
    let opened = service.call("documents.open", json!({ "path": "a.example", "password": "tiger" })).await.unwrap();
    check("document", &opened);
    assert_eq!(opened["encrypted"], true, "{opened}");
    assert!(!opened.to_string().contains("tiger"), "{opened}");

    let mut service = Service::start_with(&workspace, &kits, &[("KITION_DOCUMENT_PASSWORD", "tiger")]);
    let opened = service.call("documents.open", json!({ "path": "a.example" })).await.unwrap();
    assert_eq!(opened["encrypted"], true, "{opened}");
}
