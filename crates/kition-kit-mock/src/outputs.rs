// Copied from kition-sdk crates/kition-kit-mock/src/outputs.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `KITION_KIT_MOCK_OUTPUTS`: a kit whose `file.export` answers the files it makes as `outputs`
//! (engine contract E16).
//!
//! - `1`: it hands them over (the feature `file.takeOutput`): one file of `bytes` bytes, two stems
//!   (`stems`), or a picture for each of two pages (`pages: "1-2"`).
//! - `unlisted`: it does not list the feature, and answers the request "method not found"; a call
//!   for one page (`pages: "2"`) answers its picture in `data`, as such a kit does.
//! - `data`: it answers its one file of `bytes` bytes in `data`, however large, as a kit does that
//!   knows nothing of outputs.
//! - `timed`: as `1`, and the kit lists `file.export` with times in ticks (`time`, `timeSpan`); the
//!   answer's `note` says the ones it was given.
//!
//! The parameter `note` comes back in the answer, as a kit says something about the file it made, and
//! so does `warnings`; one page of a kit that is asked for each on its own (`unlisted`) warns of itself
//! where `lost` is true.

use std::sync::LazyLock;

use kition_kit::outputs::{Outputs, answer};
use kition_kit_process_protocol::base64;
use serde_json::{Map, Value, json};

static MODE: LazyLock<String> = LazyLock::new(|| std::env::var("KITION_KIT_MOCK_OUTPUTS").unwrap_or_default());

/// Whether `file.export` answers outputs.
pub fn on() -> bool {
    !MODE.is_empty()
}

/// Whether the kit hands them over (`file.takeOutput`).
pub fn handed_over() -> bool {
    *MODE == "1" || timed()
}

/// Whether `file.export` is listed and takes times.
pub fn timed() -> bool {
    *MODE == "timed"
}

/// The parameters of a `file.export` that takes times, as a kit that stores ticks declares them.
pub fn timed_params() -> Value {
    let tick = || json!({ "type": "integer", "unit": "tick" });
    json!({ "type": "object", "properties": {
        "format": { "type": "string" },
        "time": tick(),
        "timeSpan": { "oneOf": [
            { "type": "string", "enum": ["all"] },
            { "type": "object", "additionalProperties": false, "properties": { "start": tick(), "end": tick() } }
        ] }
    } })
}

/// The picture of page `page`: its bytes say which page it is.
fn picture(page: &str) -> Vec<u8> {
    format!("page {page}").into_bytes()
}

/// `file.export`. A new export replaces the outputs of the last one.
pub fn export(outputs: &mut Outputs, params: &Map<String, Value>) -> Value {
    let mut said = files(outputs, params);
    if let Some(note) = params.get("note") {
        said["note"] = note.clone();
    }
    if let Some(warnings) = params.get("warnings") {
        said["warnings"] = warnings.clone();
    }
    if params.get("lost") == Some(&json!(true))
        && said["data"].is_string()
        && let Some(warnings) = said["warnings"].as_array_mut()
    {
        warnings.push(json!("picture left out"));
    }
    if timed() {
        let given = |name: &str| in_name_order(params.get(name).unwrap_or(&Value::Null));
        said["note"] = json!(format!("time {}, timeSpan {}", given("time"), given("timeSpan")));
    }
    said
}

/// `value` as JSON, an object's members by name: a workspace whose JSON maps keep insertion order
/// says the same text.
fn in_name_order(value: &Value) -> String {
    let Value::Object(members) = value else { return value.to_string() };
    let mut members: Vec<_> = members.iter().collect();
    members.sort_by_key(|(name, _)| *name);
    let members: Vec<String> = members.into_iter().map(|(name, value)| format!("{}:{}", json!(name), in_name_order(value))).collect();
    format!("{{{}}}", members.join(","))
}

fn files(outputs: &mut Outputs, params: &Map<String, Value>) -> Value {
    outputs.clear();
    let pages = params.get("pages").and_then(Value::as_str);
    if params.get("stems") == Some(&Value::Bool(true)) {
        let stem = |outputs: &mut Outputs, name: &str| outputs.keep(name.as_bytes().repeat(3 << 20), &format!("Song - {name}.wav"), "audio/wav");
        return answer(&[stem(outputs, "Drums"), stem(outputs, "Bass")]);
    }
    match pages {
        Some("1-2") => answer(&["1", "2"].map(|page| outputs.keep(picture(page), &format!("Song {page}.png"), "image/png"))),
        Some(page) => json!({ "data": base64::encode(&picture(page)) }),
        None => {
            let size = params.get("bytes").and_then(Value::as_u64).and_then(|size| usize::try_from(size).ok()).unwrap_or(3);
            // A pattern no chunk's length divides, so a chunk lost or taken twice shows.
            let mut bytes = (0..=250u8).collect::<Vec<_>>().repeat(size / 251 + 1);
            bytes.truncate(size);
            if *MODE == "data" {
                return json!({ "data": base64::encode(&bytes) });
            }
            answer(&[outputs.keep(bytes, "Song.wav", "audio/wav")])
        }
    }
}
