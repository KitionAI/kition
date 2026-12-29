// Copied from kition-sdk crates/kition-kits/tests/refused_files.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A file the host says no agent may have opened ([`KitManager::with_refused_files`]: one a person has to open
//! first) is refused where every kit tool begins. A kit with a headless executable here read it all the same: the
//! refusal was asked for a kit without one only, and a batch, which has the kit describe itself first, opened the
//! file before that. `editor_only.rs` tests the kit that is there as an editor alone.
//!
//! Case: `regressions/issue-refused-file-with-an-executable`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use kition_kits::{Caller, KitDefinition, KitManager, tools};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;

const WHY: &str = "a person has to open it once";

/// The mock kit as `kit.<name>` with its executable, in a workspace with `old.<name>`, which the host refuses, and
/// `new.<name>`; the executable notes each start in `started`.
fn headless(name: &str) -> (KitManager, tempfile::TempDir) {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "creates": [{ "id": "mock.text", "extension": name }],
        "exports": [{ "extension": "txt" }],
        "agent": { "prefix": name, "tools": "document", "objectModel": true, "batch": true, "drafts": true, "export": { "command": "file.export", "data": "data" } },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
    let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("kition-mock.sh");
    let started = dir.path().join("started");
    let program =
        format!("#!/bin/sh\necho started >> '{}'\nKITION_KIT_MOCK_AS=kit.{name}:{name} exec '{}' \"$@\"\n", started.display(), mock.display());
    std::fs::write(&script, program).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    for file in ["old", "new"] {
        std::fs::write(dir.path().join(format!("{file}.{name}")), "hello").unwrap();
    }
    let old = format!("old.{name}");
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(script))])
        .with_refused_files(Arc::new(move |file| file.ends_with(&old).then(|| WHY.to_owned())));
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
