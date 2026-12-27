// Copied from kition-sdk crates/kition-kits/tests/export_warnings.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `<prefix>_export` of a kit whose export command answers `warnings`, what the file does not hold
//! (Kition Motion's Lottie export of an expression). The open editor answers here, so no kit
//! executable is needed.
//!
//! Case: `regressions/issue-export-warnings-dropped`.

use base64::Engine as _;
use kition_kits::tools;
use kition_kits::{KitDefinition, KitManager};
use serde_json::{Value, json};

/// A kit that exports json through `file.export`.
fn kit() -> &'static KitDefinition {
    let manifest = json!({
        "khp": "1.0", "id": "kit.expwarn", "name": "Kition expwarn", "version": "0.0.0",
        "formats": [{ "id": "expwarn", "extensions": ["expwarn"], "role": "edit" }],
        "exports": [{ "extension": "json" }],
        "agent": { "prefix": "expwarn", "tools": "document", "export": { "command": "file.export", "data": "data", "params": {} } },
        "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
    });
    KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

/// The open editor of `Anim.expwarn`: `run` answers the file, with the `warnings`, `note` and `files`
/// the call's parameters name.
fn editor(kits: &KitManager) {
    let bridge = kits.bridge().clone();
    let (session, mut rx) = bridge.connect();
    let document = json!({ "path": "Anim.expwarn", "kit": "kit.expwarn", "dirty": true, "revision": 1, "capabilities": [] });
    tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            let Some(id) = message["id"].as_u64() else { continue };
            let params = &message["params"]["arguments"]["steps"][0]["params"];
            let mut reply = match message["method"].as_str() {
                Some("kit/documents") => json!({ "result": { "documents": [document] } }),
                _ => {
                    let mut result = json!({ "data": base64::engine::general_purpose::STANDARD.encode("{}") });
                    for said in ["warnings", "note", "files"] {
                        if !params[said].is_null() {
                            result[said] = params[said].clone();
                        }
                    }
                    json!({ "result": { "completed": [{ "command": "file.export", "changed": false, "result": result }], "saved": false } })
                }
            };
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = json!(id);
            let _ = bridge.receive(session, &reply);
        }
    });
}

/// The answer and the text of an export with `options`.
async fn export(kits: &KitManager, options: Value) -> (Value, String) {
    let input = json!({ "path": "Anim.expwarn", "to": "out/anim.json", "options": options });
    match tools::call(kits, "expwarn_export", &input).await {
        Some(Ok(answer)) => (answer.output, answer.summary),
        Some(Err(error)) => panic!("{}", error.structured()),
        None => panic!("expwarn_export is not a kit tool"),
    }
}

#[tokio::test]
async fn an_exports_warnings_reach_the_agent() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("Anim.expwarn"), "anim").unwrap();
    let kits = KitManager::new(Some(workspace.path().canonicalize().unwrap()), vec![(kit(), None)]);
    editor(&kits);

    let lost = ["expression not exported", "Audio layers are not in a Lottie file."];
    let (answer, text) = export(&kits, json!({ "warnings": lost })).await;
    assert_eq!(answer["warnings"], json!(lost), "{answer}");
    assert!(text.ends_with(" Warnings: expression not exported; Audio layers are not in a Lottie file."), "{text}");

    let (answer, text) = export(&kits, json!({ "warnings": ["expression not exported"], "note": "The sheet is empty." })).await;
    assert_eq!((&answer["note"], &answer["warnings"]), (&json!("The sheet is empty."), &json!(["expression not exported"])), "{answer}");
    assert!(text.ends_with(" The sheet is empty. Warnings: expression not exported."), "{text}");

    // Several files, each with what it lost: the file's name comes first.
    let (answer, _) = export(&kits, json!({ "files": [{ "name": "Icon.xml", "warnings": ["blur left out"] }, { "name": "Logo.xml" }] })).await;
    assert_eq!(answer["warnings"], json!(["Icon.xml: blur left out"]), "{answer}");

    // However many a kit answers, the answer says how many there were and stays short.
    let many: Vec<String> = (0..10_000).map(|layer| format!("layer {layer}: {}", "x".repeat(1_000))).collect();
    let (answer, text) = export(&kits, json!({ "warnings": many })).await;
    let listed: Vec<&str> = answer["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert_eq!((listed.len(), listed[20]), (21, "and 9980 more"));
    assert!(listed[19].starts_with("layer 19: xxx") && listed[..20].iter().all(|warning| warning.chars().count() == 301), "{answer}");
    assert!(text.len() < 8_000 && text.ends_with("; and 9980 more."), "{} characters", text.len());

    // A kit that lost nothing adds nothing, whether it says so with an empty list or not at all.
    for options in [json!({ "warnings": [] }), json!({})] {
        let (answer, text) = export(&kits, options).await;
        assert!(answer.get("warnings").is_none() && !text.contains("Warnings"), "{answer} {text}");
    }
    kits.shutdown().await;
}
