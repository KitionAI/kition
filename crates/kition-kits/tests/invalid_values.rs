// Copied from kition-sdk crates/kition-kits/tests/invalid_values.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The stored values a document's schema does not allow (KitAgent A21a) in the agent's tools:
//! `<prefix>_check` answers them with what the kit finds, and `<prefix>_inspect` beside the
//! document, for a file the headless kit reads and for one open in its editor. A file without any
//! answers as before, with no `diagnostics` in its inspection.
//!
//! Case: `sdk.model.invalid-values/shared-path`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use base64::Engine as _;
use kition_kits::{KitDefinition, KitManager, tools};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;

fn kit(name: &str) -> &'static KitDefinition {
    let manifest = json!({
        "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
        "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
        "agent": { "prefix": name, "tools": "document", "objectModel": true, "drafts": true },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1", "features": ["file.check"] }
    });
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

/// A file of the mock that keeps its KDM state, holding one tag with `color`.
fn file(color: &str) -> String {
    let content = format!(
        concat!(
            "{{\"kdm\":1,\"kit\":\"kit.mock\",\"docId\":\"0193a5c4-0000-7000-8000-000000000001\",\"schemaVersion\":1,\"objects\":{{\n",
            "\"note\":{{\"$type\":\"Note\",\"tags\":[\"tag\"],\"text\":\"plan\"}},\n",
            "\"tag\":{{\"$type\":\"Tag\",\"color\":\"{}\",\"later\":7,\"name\":\"Work\"}}\n}}}}\n"
        ),
        color
    );
    format!("plan\n%%kition-mock-kdm-state%%\n{}", base64::engine::general_purpose::STANDARD.encode(content))
}

async fn call(kits: &KitManager, tool: &str, input: Value) -> Value {
    match tools::call(kits, tool, &input).await {
        Some(Ok(output)) => output.output,
        Some(Err(error)) => panic!("{tool}: {}", error.structured()),
        None => panic!("{tool} is not a kit tool"),
    }
}

#[tokio::test]
async fn a_closed_file_tells_them_in_its_check_and_its_inspection() {
    let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("kition-ivclosed-mock.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nKITION_KIT_MOCK_AS=kit.ivclosed:ivclosed KITION_KIT_MOCK_SCHEMA=every-kind KITION_KIT_MOCK_FILE_KDM_STATE=1 exec '{}' \"$@\"\n",
            mock.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path().join("bad.ivclosed"), file("blue")).unwrap();
    std::fs::write(dir.path().join("good.ivclosed"), file("red")).unwrap();
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit("ivclosed"), Some(script))]);

    let told = json!([{
        "code": "mock.invalid-value", "severity": "warning", "target": { "objectId": "tag", "path": "color" },
        "message": "`color` stores \"blue\", which its schema does not allow (is `blue`, not one of `red`, `green`): the file keeps the value, but it may be read as absent or as the default."
    }]);
    assert_eq!(call(&kits, "ivclosed_check", json!({ "path": "bad.ivclosed" })).await["diagnostics"], told);
    let inspected = call(&kits, "ivclosed_inspect", json!({ "path": "bad.ivclosed" })).await;
    assert_eq!(inspected["diagnostics"], told, "{inspected}");

    // An undeclared field (`later`) is no fault, and a file without a bad value answers as before.
    assert_eq!(call(&kits, "ivclosed_check", json!({ "path": "good.ivclosed" })).await["diagnostics"], json!([]));
    let inspected = call(&kits, "ivclosed_inspect", json!({ "path": "good.ivclosed" })).await;
    assert!(inspected.get("diagnostics").is_none(), "{inspected}");
    // Reading is all it did.
    assert_eq!(std::fs::read_to_string(dir.path().join("bad.ivclosed")).unwrap(), file("blue"));
    kits.shutdown().await;
}

#[tokio::test]
async fn an_open_editor_s_inspection_answers_them_in_the_same_place() {
    let kit = kit("ivopen");
    let kits = KitManager::new(Some(std::env::temp_dir()), vec![(kit, None)]);
    let bridge = kits.bridge().clone();
    let (session, mut rx) = bridge.connect();
    let told =
        json!([{ "code": "ivopen.invalid-value", "severity": "warning", "target": { "objectId": "tag", "path": "color" }, "message": "Told." }]);
    let answered = told.clone();
    tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            let Some(id) = message["id"].as_u64() else { continue };
            let mut reply = match (message["method"].as_str(), message["params"]["tool"].as_str()) {
                (Some("kit/documents"), _) => {
                    json!({ "result": { "documents": [{ "path": "a.ivopen", "kit": kit.id, "dirty": false, "revision": 1, "capabilities": [] }] } })
                }
                (Some("kit/call"), Some("inspect")) => {
                    json!({ "result": { "document": { "summary": "1 tag", "details": { "tags": 1 }, "diagnostics": answered } } })
                }
                _ => json!({ "error": { "code": -32000, "message": "unexpected call" } }),
            };
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = json!(id);
            let _ = bridge.receive(session, &reply);
        }
    });
    let inspected = call(&kits, "ivopen_inspect", json!({ "path": "a.ivopen" })).await;
    assert_eq!((&inspected["live"], &inspected["diagnostics"]), (&json!(true), &told), "{inspected}");
    assert!(inspected["document"].get("diagnostics").is_none(), "{inspected}");
    kits.shutdown().await;
}
