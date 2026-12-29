// Copied from kition-sdk crates/kition-kits/tests/unified_run_context.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A unified tool (`kit_*`) takes what any of the server's kits takes, and the kit of the file decides: a step's
//! `on` runs in a kit that takes it, and a kit that takes no run context (`agent.on: "none"`) refuses it. What the
//! tool lists says beforehand which kits take it.
//!
//! Its own test binary: the unified tool set is a switch for the whole process.
//!
//! Case: `regressions/issue-unified-tool-arguments`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use kition_kits::{KitDefinition, KitManager, tools};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;

#[tokio::test]
async fn a_steps_objects_go_to_the_kit_that_takes_them_and_are_refused_by_one_that_does_not() {
    let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    tools::set_unified(true);
    let dir = tempfile::tempdir().unwrap();
    // The one that takes none is the first by its id.
    let kits = [("unctxa", json!("none")), ("unctxb", json!("ids"))].map(|(name, on)| {
        let manifest = json!({
            "khp": "1.0", "id": format!("kit.{name}"), "name": format!("Kition {name}"), "version": "0.0.0",
            "formats": [{ "id": name, "extensions": [name], "role": "edit" }],
            "agent": { "prefix": name, "tools": "document", "on": on },
            "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
        });
        let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
        let script = dir.path().join(format!("kition-{name}-mock.sh"));
        let program = format!("#!/bin/sh\nKITION_KIT_MOCK_AS=kit.{name}:{name} KITION_KIT_MOCK_PARTS=slides exec '{}' \"$@\"\n", mock.display());
        std::fs::write(&script, program).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join(format!("a.{name}")), "a1|a2").unwrap();
        (kit, Some(script))
    });
    let kits = KitManager::new(Some(dir.path().to_path_buf()), kits.into());

    let specs = tools::installed(&kits);
    let run = specs.iter().find(|spec| spec.name == "kit_run").unwrap_or_else(|| panic!("kit_run is offered"));
    let on = &run.input_schema["properties"]["steps"]["items"]["properties"]["on"];
    let said = on["description"].as_str().unwrap_or_default();
    assert!(said.starts_with("For Kition unctxb only: The objects the step acts on"), "{on}");
    let command = &run.input_schema["properties"]["steps"]["items"]["properties"]["command"];
    assert!(!command["description"].as_str().unwrap_or_default().contains("only:"), "{command}");

    let input = |name: &str| json!({ "path": format!("a.{name}"), "steps": [{ "command": "shape.text", "on": ["s1"], "params": { "text": "B1" } }] });
    let call = async |name: &str| -> Result<Value, Value> {
        match tools::call(&kits, "kit_run", &input(name)).await.expect("a kit tool") {
            Ok(output) => Ok(output.output),
            Err(error) => Err(error.structured()["error"].clone()),
        }
    };
    let taken = call("unctxb").await.unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(taken["saved"], true, "{taken}");
    assert_eq!(std::fs::read_to_string(dir.path().join("a.unctxb")).unwrap(), "B1|a2");
    let refused = call("unctxa").await.expect_err("a kit that takes no run context");
    assert_eq!(refused["code"], "invalid-params", "{refused}");
    assert!(refused["message"].as_str().unwrap_or_default().contains("`on` is not taken: the kit takes no run context"), "{refused}");
    assert_eq!(std::fs::read_to_string(dir.path().join("a.unctxa")).unwrap(), "a1|a2");
    kits.shutdown().await;
}
