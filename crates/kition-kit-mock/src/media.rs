// Copied from kition-sdk crates/kition-kit-mock/src/media.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `KITION_KIT_MOCK_MEDIA=1`: the commands a motion kit reads a media file with, for the tool that
//! runs them without a project (`motion_media`). As in such a kit, each has a closed schema, takes
//! and answers its times in ticks, and names its source as its schema says: `media.*` a `file`,
//! `footage.analyze` the `footage`.

use std::sync::LazyLock;

use kition_kit_process_protocol::types::CommandInfo;
use kition_kit_process_protocol::{ErrorReason, RpcError};
use serde_json::{Map, Value, json};

const TICKS: i64 = kition_kdm::tick::TICKS_PER_SECOND;

static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("KITION_KIT_MOCK_MEDIA").is_some());

/// Each command: its id, its parameters, the required one, and its answer's members.
fn declared() -> Vec<(&'static str, Value, &'static str, Value)> {
    let (tick, text) = (|| json!({ "type": "integer", "unit": "tick" }), || json!({ "type": "string" }));
    vec![
        (
            "footage.analyze",
            json!({ "footage": text(), "full": { "type": "boolean" }, "compact": { "type": "boolean" }, "montageDuration": tick() }),
            "footage",
            json!({ "footage": text(), "duration": tick() }),
        ),
        ("media.probe", json!({ "file": text() }), "file", json!({ "file": text(), "duration": tick() })),
        (
            "media.audioReport",
            json!({ "file": text(), "minSilence": tick() }),
            "file",
            json!({ "file": text(), "duration": tick(), "minSilence": tick(), "beats": { "type": "array", "unit": "tick", "items": { "type": "number" } } }),
        ),
    ]
}

/// The commands, none unless the mode is on.
pub fn commands() -> Vec<CommandInfo> {
    let listed = if *ON { declared() } else { Vec::new() };
    listed
        .into_iter()
        .map(|(id, params, source, output)| CommandInfo {
            id: id.to_owned(),
            title: id.to_owned(),
            description: None,
            group: id.split('.').next().unwrap_or_default().to_owned(),
            params: json!({ "type": "object", "additionalProperties": false, "properties": params, "required": [source] }),
            output: Some(json!({ "type": "object", "properties": output })),
            mutates: false,
            enabled: true,
            menu: Vec::new(),
            shortcut: None,
            keywords: Vec::new(),
        })
        .collect()
}

/// What `command` answers; `None` when it is none of these.
pub fn execute(command: &str, params: &Map<String, Value>) -> Option<Result<Value, RpcError>> {
    let (_, takes, source, _) = declared().into_iter().find(|(id, ..)| *ON && *id == command)?;
    let refused = |why: String| Some(Err(RpcError::kit_detail(ErrorReason::InvalidParams, why)));
    for (name, value) in params {
        match takes.get(name) {
            None => return refused(format!("`{command}` has no parameter `{name}`")),
            Some(takes) if takes["unit"] == "tick" && !value.is_i64() => return refused(format!("`{name}` is a whole number of ticks")),
            Some(_) => {}
        }
    }
    let Some(file) = params.get(source).and_then(Value::as_str) else { return refused(format!("`{source}` is required")) };
    let mut answer = json!({ source: file, "duration": 15 * TICKS });
    if command == "media.audioReport" {
        answer["minSilence"] = params.get("minSilence").cloned().unwrap_or(json!(TICKS / 4));
        answer["beats"] = json!([TICKS / 2, TICKS]);
    }
    Some(Ok(answer))
}
