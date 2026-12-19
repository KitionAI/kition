//! The install-level usage state (`kition.desktop.state.v1.json` in the app
//! data folder): how long and how much Kition has been used on this computer,
//! and what the proactive surfaces have shown. Plain JSON, local only; the
//! renderer owns its fields and this file only keeps one JSON object.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::workspace::safety::write_atomically;

const STATE_FILE: &str = "kition.desktop.state.v1.json";

fn state_file(data_dir: &Path) -> PathBuf {
    data_dir.join(STATE_FILE)
}

/// `{ state }`: the stored object, or `null` when there is no file yet or it
/// does not hold a JSON object (the renderer then starts from a fresh state).
pub fn read(data_dir: &Path) -> io::Result<Value> {
    let raw = match fs::read_to_string(state_file(data_dir)) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(json!({ "state": null }));
        }
        Err(error) => return Err(error),
    };
    let state = serde_json::from_str::<Value>(&raw)
        .ok()
        .filter(Value::is_object)
        .unwrap_or(Value::Null);
    Ok(json!({ "state": state }))
}

/// Replaces the stored object with the request's `state`, which must be an object.
pub fn write(data_dir: &Path, state: Option<&Value>) -> io::Result<()> {
    let Some(state) = state.filter(|value| value.is_object()) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the desktop state must be a JSON object",
        ));
    };
    let payload = serde_json::to_string_pretty(state).map_err(io::Error::other)?;
    write_atomically(&state_file(data_dir), format!("{payload}\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_null_without_a_file_and_back_what_was_written() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let missing = read(dir.path()).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(missing, json!({ "state": null }));

        let state = json!({ "savedEdits": 3, "tips": { "seen": ["kit-commands"] } });
        write(dir.path(), Some(&state)).unwrap_or_else(|err| panic!("{err}"));
        let stored = read(dir.path()).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(stored, json!({ "state": state }));
        assert!(dir.path().join(STATE_FILE).is_file());
    }

    #[test]
    fn reads_null_from_a_file_that_is_not_an_object() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        fs::write(dir.path().join(STATE_FILE), "[1, 2").unwrap_or_else(|err| panic!("{err}"));
        let broken = read(dir.path()).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(broken, json!({ "state": null }));
        fs::write(dir.path().join(STATE_FILE), "[1, 2]").unwrap_or_else(|err| panic!("{err}"));
        let array = read(dir.path()).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(array, json!({ "state": null }));
    }

    #[test]
    fn refuses_a_state_that_is_not_an_object() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        assert!(write(dir.path(), None).is_err());
        assert!(write(dir.path(), Some(&json!([1]))).is_err());
        assert!(!dir.path().join(STATE_FILE).exists());
    }
}
