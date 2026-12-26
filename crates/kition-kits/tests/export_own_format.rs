// Copied from kition-sdk crates/kition-kits/tests/export_own_format.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `<prefix>_export` of a file in the format it already is (plan 2026-11-29 "DSH plugin fits DSH",
//! P5): asked for "a pptx" of a `.pptx`, the agent got "cannot export `pptx`: the formats are pdf,
//! png, or jpg" and gave the file as it was. Now the file is its own export: without `to`, or with
//! `to` naming the file, the answer says it already is (`already: true`) and nothing is written;
//! another `to` gets a copy as the file is on disk, under the next free name; a document with
//! edits its file does not have yet is refused, nothing written; another format goes on to the
//! kit's own export as before.
//!
//! Case: `regressions/issue-export-own-format`.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use kition_kits::tools;
use kition_kits::{Caller, KitDefinition, KitManager};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;
use binary::mock_binary;

fn kit(name: &str) -> &'static KitDefinition {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "agent": { "prefix": name, "tools": "document" },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

fn as_kit(dir: &Path, mock: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join(format!("kition-{name}-mock.sh"));
    std::fs::write(&script, format!("#!/bin/sh\nKITION_KIT_MOCK_AS=kit.{name}:{name} exec '{}' \"$@\"\n", mock.display()))
        .unwrap_or_else(|err| panic!("{err}"));
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|err| panic!("{err}"));
    script
}

async fn call(kits: &KitManager, tool: &str, input: Value) -> Result<Value, Value> {
    match tools::call(kits, tool, &input).await {
        Some(Ok(output)) => Ok(output.output),
        Some(Err(error)) => Err(error.structured()),
        None => panic!("{tool} is not a kit tool"),
    }
}

#[tokio::test]
async fn a_file_is_its_own_export_in_its_own_format() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let bin = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(workspace.path().join("deck.exown"), "a1|a2").unwrap_or_else(|err| panic!("{err}"));
    let kit = kit("exown");
    let kits = KitManager::new(Some(workspace.path().to_path_buf()), vec![(kit, Some(as_kit(bin.path(), &mock, "exown")))]);
    kits.open(Caller::Agent, "deck.exown").await.unwrap_or_else(|err| panic!("{err}"));

    for input in [
        json!({"path":"deck.exown","to":"deck.exown"}),
        json!({"path":"deck.exown","to":"","format":"exown"}),
        json!({"path":"deck.exown","to":"deck","format":"EXOWN"}),
    ] {
        let answer = call(&kits, "exown_export", input.clone()).await.unwrap_or_else(|error| panic!("{input}: {error}"));
        assert_eq!(answer["already"], true, "{answer}");
        assert_eq!(answer["files"], json!([{"path":"deck.exown","created":false}]), "{answer}");
    }
    assert_eq!(std::fs::read_dir(workspace.path()).unwrap_or_else(|err| panic!("{err}")).count(), 1, "nothing was written");

    let copied =
        call(&kits, "exown_export", json!({"path":"deck.exown","to":"out/Deck","format":"exown"})).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(copied["files"][0]["path"], "out/Deck.exown", "{copied}");
    assert_eq!(std::fs::read_to_string(workspace.path().join("out/Deck.exown")).unwrap_or_default(), "a1|a2");
    let again = call(&kits, "exown_export", json!({"path":"deck.exown","to":"out/Deck.exown"})).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(again["files"][0]["path"], "out/Deck 2.exown", "a new file never replaces one: {again}");

    // Edits the file does not have yet: no copy of the stale file.
    call(&kits, "exown_run", json!({"path":"deck.exown","save":false,"steps":[{"command":"text.append","params":{"text":"X"}}]}))
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    let refused = call(&kits, "exown_export", json!({"path":"deck.exown","to":"out/Later.exown"}))
        .await
        .err()
        .unwrap_or_else(|| panic!("a dirty document is not copied"));
    assert_eq!(refused["error"]["code"], "invalid-params", "{refused}");
    assert!(!workspace.path().join("out/Later.exown").exists());

    // Nor is the stale file named as the export, or one that is not there.
    let stale = call(&kits, "exown_export", json!({"path":"deck.exown","to":"deck.exown"})).await.err().unwrap_or_else(|| panic!("dirty"));
    assert_eq!(stale["error"]["code"], "invalid-params", "{stale}");
    let missing = call(&kits, "exown_export", json!({"path":"gone.exown","format":"exown"})).await.err().unwrap_or_else(|| panic!("no file"));
    assert_eq!(missing["error"]["code"], "not-found", "{missing}");

    // Another format goes to the kit's own export, which this kit has none of.
    let other = call(&kits, "exown_export", json!({"path":"deck.exown","to":"deck.pdf"})).await.err().unwrap_or_else(|| panic!("no export"));
    assert_eq!(other["error"]["code"], "unsupported", "{other}");
    kits.shutdown().await;
}

/// Two calls that copy to the same name at the same time make two files: neither is lost under the
/// other, and each answer names the file it wrote.
#[tokio::test]
async fn copies_made_at_once_each_get_a_file() {
    let Some(mock) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return;
    };
    let bin = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let kit = kit("exmany");
    let names: Vec<String> = (0..8).map(|index| format!("from{index}.exmany")).collect();
    for name in &names {
        std::fs::write(workspace.path().join(name), name).unwrap_or_else(|err| panic!("{err}"));
    }
    let kits = KitManager::new(Some(workspace.path().to_path_buf()), vec![(kit, Some(as_kit(bin.path(), &mock, "exmany")))]);
    let copies: Vec<_> = names
        .iter()
        .map(|name| {
            let (kits, name) = (kits.clone(), name.clone());
            tokio::spawn(async move {
                let answer =
                    call(&kits, "exmany_export", json!({"path":name,"to":"out/Copy.exmany"})).await.unwrap_or_else(|error| panic!("{error}"));
                (name, answer["files"][0]["path"].as_str().unwrap_or_default().to_owned())
            })
        })
        .collect();
    for copy in copies {
        let (name, written) = copy.await.unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(std::fs::read_to_string(workspace.path().join(&written)).unwrap_or_default(), name, "{written}");
    }
    assert_eq!(std::fs::read_dir(workspace.path().join("out")).unwrap_or_else(|err| panic!("{err}")).count(), names.len());
    kits.shutdown().await;
}
