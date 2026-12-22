// Copied from kition-sdk crates/kition-kits/tests/media_tool.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The tool that reads a workspace media file without a project (`motion_media`), on a kit that
//! declares those commands as Motion does: every operation names its source as the command it runs
//! does, and its times are seconds, given and answered, where the command takes and answers ticks.
//!
//! Cases: `sdk.agent.media-tool/source`, `sdk.agent.media-tool/seconds`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use kition_kits::{KitDefinition, KitManager, tools};
use serde_json::{Value, json};

#[path = "support/binary.rs"]
mod binary;

/// The mock kit as `kit.motion`, on a workspace with `source.mp4`.
fn motion() -> (KitManager, tempfile::TempDir) {
    let manifest = json!({
        "khp": "1.0", "id": "kit.motion", "name": "Kition Motion", "version": "0.0.0",
        "formats": [{ "id": "mock.text", "extensions": ["kmotion"], "role": "edit" }],
        "creates": [{ "id": "mock.text", "extension": "kmotion" }],
        "agent": { "prefix": "motion", "tools": "document" },
        "headless": { "executable": "kition-motion", "protocol": "kition-kit/1" }
    });
    let kit = KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"));
    let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("kition-motion");
    std::fs::write(&script, format!("#!/bin/sh\nKITION_KIT_MOCK_MEDIA=1 KITION_KIT_MOCK_AS=kit.motion:kmotion exec '{}' \"$@\"\n", mock.display()))
        .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path().join("source.mp4"), "a movie").unwrap();
    (KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(script))]), dir)
}

async fn media(kits: &KitManager, input: Value) -> Result<Value, Value> {
    match tools::call(kits, "motion_media", &input).await {
        Some(Ok(output)) => Ok(output.output),
        Some(Err(error)) => Err(error.structured()["error"].clone()),
        None => panic!("motion_media is not a kit tool"),
    }
}

#[tokio::test]
async fn each_operation_names_its_source_as_its_command_does() {
    let (kits, _dir) = motion();
    // The first call of Motion's guide.
    let analyzed = media(&kits, json!({ "command": "analyze", "file": "source.mp4" })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(analyzed["footage"], "source.mp4", "{analyzed}");
    let probed = media(&kits, json!({ "command": "probe", "file": "source.mp4" })).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(probed["file"], "source.mp4", "{probed}");

    // The source is named once.
    for (command, name) in [("analyze", "footage"), ("analyze", "file"), ("probe", "file"), ("probe", "files")] {
        let refused = media(&kits, json!({ "command": command, "file": "source.mp4", "params": { name: "other.mp4" } })).await.unwrap_err();
        assert_eq!(refused["code"], "invalid-params", "{refused}");
        assert!(refused["message"].as_str().unwrap_or_default().contains("Name the source in file"), "{refused}");
    }
    kits.shutdown().await;
}

#[tokio::test]
async fn its_times_are_seconds_given_and_answered() {
    let (kits, dir) = motion();
    let probed = media(&kits, json!({ "command": "probe", "file": "source.mp4", "output": "probe.json" })).await;
    assert_eq!(probed.unwrap_or_else(|error| panic!("{error}"))["duration"], 15);
    let written: Value = serde_json::from_slice(&std::fs::read(dir.path().join("probe.json")).unwrap()).unwrap();
    assert_eq!(written["duration"], 15, "the file says what the answer says");

    let report = |silence: Value| json!({ "command": "audio-report", "file": "source.mp4", "params": { "minSilence": silence } });
    let reported = media(&kits, report(json!(0.75))).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(reported, json!({ "file": "source.mp4", "duration": 15, "minSilence": 0.75, "beats": [0.5, 1] }));
    // Ticks are no second form.
    let refused = media(&kits, report(json!(190_512_000_000_i64))).await.unwrap_err();
    assert_eq!(refused["code"], "invalid-params", "{refused}");
    assert!(refused["message"].as_str().unwrap_or_default().contains("`params.minSilence` is a time"), "{refused}");
    kits.shutdown().await;
}
