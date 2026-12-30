// Copied from kition-sdk crates/kition-kits/tests/refused_files.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A file the host says no agent may have opened ([`KitManager::with_refused_files`]: one a person has to open
//! first) is refused where every kit tool begins. A kit with a headless executable here read it all the same: the
//! refusal was asked for a kit without one only, and a batch, which has the kit describe itself first, opened the
//! file before that. `editor_only.rs` tests the kit that is there as an editor alone.
//!
//! So is a file that a call reads for something else: what a new one is made from, open in an editor or not, and the
//! sources of Motion's media tool.
//!
//! Case: `regressions/issue-refused-file-with-an-executable`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use kition_kits::{Caller, KitDefinition, KitError, KitManager, TemplateRequest, tools};
use serde_json::{Map, Value, json};

#[path = "support/binary.rs"]
mod binary;

const WHY: &str = "a person has to open it once";

/// The mock kit as `kit.<name>` with its executable, in a workspace with `old.<name>`, which the host refuses, and
/// `new.<name>`; the executable notes each start in `started`.
fn headless(name: &str) -> (KitManager, tempfile::TempDir) {
    headless_for(name, name)
}

/// [`headless`] for files of `extension`. The host refuses every file named `old`.
fn headless_for(name: &str, extension: &str) -> (KitManager, tempfile::TempDir) {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [extension], "role": "edit" }],
        "creates": [{ "id": "mock.text", "extension": extension }],
        "exports": [{ "extension": "txt" }],
        "agent": { "prefix": name, "tools": "document", "objectModel": true, "batch": true, "drafts": true, "export": { "command": "file.export", "data": "data" } },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
    let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("kition-mock.sh");
    let started = dir.path().join("started");
    let does = format!("KITION_KIT_MOCK_AS=kit.{name}:{extension} KITION_KIT_MOCK_TEMPLATES=1 KITION_KIT_MOCK_MEDIA=1");
    let program = format!("#!/bin/sh\necho started >> '{}'\n{does} exec '{}' \"$@\"\n", started.display(), mock.display());
    std::fs::write(&script, program).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    for file in ["old", "new"] {
        std::fs::write(dir.path().join(format!("{file}.{extension}")), "hello").unwrap();
    }
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(script))])
        .with_refused_files(Arc::new(|file| file.file_stem().is_some_and(|name| name == "old").then(|| WHY.to_owned())));
    (kits, dir)
}

/// Each tool is the first call of its kit in this process, so nothing of the kit is known yet and the call would
/// have to ask it: the batch's description, the run's times.
#[tokio::test]
async fn a_refused_file_is_opened_by_no_tool_of_a_kit_with_an_executable() {
    let calls: [(&str, Value); 8] = [
        ("inspect", json!({})),
        ("commands", json!({ "query": "text" })),
        ("run", json!({ "steps": [{ "command": "text.append", "params": { "text": "!" } }] })),
        ("query", json!({ "objects": ["root"] })),
        ("batch", json!({ "ops": [{ "op": "delete", "id": "tag:a" }] })),
        ("check", json!({})),
        ("export", json!({ "format": "txt" })),
        ("draft_ready", json!({})),
    ];
    for (action, given) in calls {
        for unified in [false, true] {
            let name = format!("rf{}{}", action.replace('_', ""), if unified { "u" } else { "" });
            let (kits, dir) = headless(&name);
            let mut input = given.clone();
            input["path"] = json!(format!("old.{name}"));
            let tool = if unified { format!("kit_{action}") } else { format!("{name}_{action}") };
            let answer = tools::call(&kits, &tool, &input).await.unwrap_or_else(|| panic!("{tool} is not a kit tool"));
            let refused = answer.err().unwrap_or_else(|| panic!("{tool} read a refused file")).structured();
            assert_eq!(refused["error"]["code"], "unsupported", "{tool}: {refused}");
            assert_eq!(refused["error"]["message"], format!("`old.{name}`: {WHY}."), "{tool}");
            assert!(!dir.path().join("started").exists(), "{tool} started the kit");
            assert_eq!(std::fs::read(dir.path().join(format!("old.{name}"))).unwrap(), b"hello");
            kits.shutdown().await;
        }
    }
}

#[tokio::test]
async fn nor_is_a_new_file_made_from_it() {
    let (kits, dir) = headless("rfcreate");
    let made = tools::call(&kits, "rfcreate_create", &json!({ "path": "made.rfcreate", "from": "old.rfcreate" })).await;
    let refused = made.expect("a kit tool").err().unwrap_or_else(|| panic!("made from a refused file")).structured();
    assert_eq!(refused["error"]["message"], format!("`old.rfcreate`: {WHY}."), "{refused}");
    assert!(!dir.path().join("made.rfcreate").exists() && !dir.path().join("started").exists());
}

/// The call's error message, when it is refused.
async fn refusal(kits: &KitManager, tool: &str, input: Value) -> Option<String> {
    let answer = tools::call(kits, tool, &input).await.unwrap_or_else(|| panic!("{tool} is not a kit tool"));
    let refused = answer.err()?.structured();
    Some(refused["error"]["message"].as_str().unwrap_or_default().to_owned())
}

/// The document an editor has open is there for the agent, by that editor. What a new file is made from is read from
/// the disk by the kit's program all the same, so the host's refusal holds.
#[tokio::test]
async fn nor_is_a_new_file_made_from_it_while_an_editor_has_it_open() {
    let (kits, dir) = headless("rflive");
    let bridge = kits.bridge().clone();
    let (session, mut asked) = bridge.connect();
    tokio::spawn(async move {
        while let Some(message) = asked.recv().await {
            let Some(id) = message["id"].as_u64() else { continue };
            let result = if message["method"] == "kit/documents" {
                json!({ "documents": [{ "path": "old.rflive", "kit": "kit.rflive", "dirty": false, "revision": 1 }] })
            } else {
                json!({ "document": { "summary": "As the editor has it" } })
            };
            let _ = bridge.receive(session, &json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        }
    });
    let why = format!("`old.rflive`: {WHY}.");
    let made = refusal(&kits, "rflive_create", json!({ "path": "made.rflive", "from": "old.rflive" })).await;
    assert_eq!(made.as_deref(), Some(why.as_str()));
    // A host's own call of the manager for an agent.
    let make = async |caller, template: &str, assets: Option<&str>, path: &str| {
        let request = TemplateRequest { assets: assets.map(str::to_owned), ..TemplateRequest::default() };
        kits.instantiate(caller, Some("kit.rflive"), template, path, request).await.map_err(|error: KitError| error.to_string())
    };
    assert_eq!(make(Caller::Agent, "old.rflive", None, "made.rflive").await.err().as_deref(), Some(why.as_str()));
    assert_eq!(make(Caller::Agent, "new.rflive", Some("old.rflive"), "made.rflive").await.err().as_deref(), Some(why.as_str()));
    assert!(!dir.path().join("made.rflive").exists() && !dir.path().join("started").exists());

    // The editor had it open all the while, and an agent's call on it goes there.
    let read = tools::call(&kits, "rflive_inspect", &json!({ "path": "old.rflive" })).await.expect("a kit tool");
    let read = read.unwrap_or_else(|error| panic!("{}", error.structured())).output;
    assert_eq!((&read["live"], &read["document"]["summary"]), (&json!(true), &json!("As the editor has it")));

    // The kit makes files from such files: for a person, and from any other for an agent.
    make(Caller::User, "old.rflive", None, "theirs.rflive").await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(refusal(&kits, "rflive_create", json!({ "path": "made.rflive", "from": "new.rflive" })).await, None);
    assert_eq!(std::fs::read(dir.path().join("made.rflive")).unwrap(), b"hello");
    kits.shutdown().await;
}

/// Motion's media tool copies its sources for its program: no refused one, whichever of them it is.
#[tokio::test]
async fn nor_does_the_media_tool_read_it() {
    let (kits, dir) = headless_for("motion", "kmotion");
    for input in [
        json!({ "command": "probe", "file": "old.kmotion" }),
        json!({ "command": "concat", "file": "old.kmotion", "output": "all.mp4", "params": { "files": ["new.kmotion"] } }),
        json!({ "command": "concat", "file": "new.kmotion", "output": "all.mp4", "params": { "files": ["new.kmotion", "old.kmotion"] } }),
    ] {
        let refused = refusal(&kits, "motion_media", input.clone()).await;
        assert_eq!(refused, Some(format!("`old.kmotion`: {WHY}.")), "{input}");
    }
    assert!(!dir.path().join("started").exists(), "the kit was started");
    assert_eq!(refusal(&kits, "motion_media", json!({ "command": "probe", "file": "new.kmotion" })).await, None);
    kits.shutdown().await;
}

/// Nor is it the picture a new photo is made of, for the tool or for a host's own call for an agent.
#[tokio::test]
async fn nor_is_a_photo_made_of_it() {
    let (kits, dir) = headless_for("photo", "psd");
    std::fs::write(dir.path().join("old.png"), "a picture").unwrap();
    let why = format!("`old.png`: {WHY}.");
    let refused = refusal(&kits, "photo_create", json!({ "path": "made.psd", "source": "old.png" })).await;
    assert_eq!(refused.as_deref(), Some(why.as_str()));
    let make = async |caller| {
        let options = Map::from_iter([("source".into(), json!("old.png"))]);
        kits.create_at(caller, "made.psd", options).await.err().map(|error| error.to_string())
    };
    assert_eq!(make(Caller::Agent).await.as_deref(), Some(why.as_str()));
    assert!(!dir.path().join("made.psd").exists() && !dir.path().join("started").exists());
    // A person's reaches the kit, which this one, having no pictures, cannot place.
    let placed = make(Caller::User).await.unwrap_or_default();
    assert!(!placed.contains(WHY) && dir.path().join("started").exists(), "{placed}");
    kits.shutdown().await;
}

/// What asks the manager itself, beside the tools, is refused the same; the person is not, nor is any other file.
#[tokio::test]
async fn the_manager_gives_it_to_a_person_and_to_no_agent() {
    let (kits, _dir) = headless("rfmanager");
    let refused = kits.open(Caller::Agent, "old.rfmanager").await.err().unwrap_or_else(|| panic!("opened for an agent"));
    assert_eq!(refused.to_string(), format!("`old.rfmanager`: {WHY}."));
    let other = tools::call(&kits, "rfmanager_inspect", &json!({ "path": "new.rfmanager" })).await;
    assert!(matches!(other, Some(Ok(_))), "{other:?}");
    let missing = kits.open(Caller::Agent, "none.rfmanager").await.err().unwrap_or_else(|| panic!("opened what is not there"));
    assert!(!missing.to_string().contains(WHY), "{missing}");
    kits.open(Caller::User, "old.rfmanager").await.unwrap_or_else(|error| panic!("{error}"));
    kits.shutdown().await;
}
