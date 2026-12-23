// Copied from kition-sdk crates/kition-kit-mock/src/outputs.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! `KITION_KIT_MOCK_OUTPUTS`: a kit whose `file.export` answers the files it makes as `outputs`
//! (engine contract E16).
//!
//! - `1`: it hands them over (the feature `file.takeOutput`): one file of `bytes` bytes, two stems
//!   (`stems`), or a picture for each of two pages (`pages: "1-2"`).
//! - `unlisted`: it does not list the feature, and answers the request "method not found"; a call
//!   for one page (`pages: "2"`) answers its picture in `data`, as such a kit does.
//!
//! The parameter `note` comes back in the answer, as a kit says something about the file it made.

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
    *MODE == "1"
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
    said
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
            answer(&[outputs.keep(bytes, "Song.wav", "audio/wav")])
        }
    }
}
