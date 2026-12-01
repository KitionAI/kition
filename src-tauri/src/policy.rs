//! Default preferences an administrator sets for kits (Kition Desktop host action
//! `policy.preferences`; docs/kits.md). The policy file lives where only an administrator writes:
//! `/Library/Application Support/Kition/policy.json` on macOS, `%ProgramData%\Kition\policy.json`
//! on Windows, `/etc/kition/policy.json` elsewhere. A kit reads only its own entry, and only reads:
//!
//! ```json
//! { "kits": { "kit.pdf": { "preferences": { "protect.removeHiddenOnClose": true }, "locked": ["protect.removeHiddenOnClose"] } } }
//! ```
//!
//! `preferences` are the kit's defaults (names of its own, values plain JSON: text, numbers,
//! booleans, and lists of them); `locked` names the ones the person may not change. A missing,
//! unreadable, or malformed file is no policy.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::request::Request;

type CommandResult<T = Value> = Result<T, String>;

const MAX_POLICY_BYTES: u64 = 256 * 1024;
const MAX_NAME: usize = 100;

/// Where this platform keeps the administrator's policy file.
pub fn policy_path() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/Kition/policy.json")
    } else if cfg!(windows) {
        std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
            .join("Kition")
            .join("policy.json")
    } else {
        PathBuf::from("/etc/kition/policy.json")
    }
}

fn plain(value: &Value) -> bool {
    match value {
        Value::Bool(_) | Value::Number(_) => true,
        Value::String(text) => text.len() <= 4096,
        Value::Array(items) => {
            items.len() <= 256
                && items.iter().all(|item| {
                    matches!(item, Value::Bool(_) | Value::Number(_) | Value::String(_))
                })
        }
        _ => false,
    }
}

fn name(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_NAME
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The kit `kit`'s preferences and locked names in the policy `text`; none for anything malformed.
pub fn kit_policy(text: &str, kit: &str) -> Value {
    let entry = serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|policy| policy.get("kits")?.get(kit).cloned());
    let preferences: Map<String, Value> = entry
        .as_ref()
        .and_then(|entry| entry.get("preferences")?.as_object().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|(key, value)| name(key) && plain(value))
        .collect();
    let locked: Vec<String> = entry
        .as_ref()
        .and_then(|entry| entry.get("locked")?.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|key| key.as_str().map(str::to_owned))
        .filter(|key| name(key))
        .collect();
    json!({ "preferences": preferences, "locked": locked })
}

fn read(path: &Path) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_POLICY_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// `ReadKitPolicy`: the administrator's defaults for the kit `kit`.
#[tauri::command]
pub async fn read_kit_policy(request: Option<Value>) -> CommandResult {
    let kit = Request::new(request).str("kit");
    if !kit.starts_with("kit.") || !name(&kit) {
        return Err("a kit id is kit.<name>".into());
    }
    let text = tauri::async_runtime::spawn_blocking(|| read(&policy_path()))
        .await
        .map_err(|error| error.to_string())?;
    Ok(text.map_or_else(
        || json!({ "preferences": {}, "locked": [] }),
        |text| kit_policy(&text, &kit),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kit_reads_only_its_own_plain_defaults() {
        let policy = r#"{ "kits": {
            "kit.pdf": { "preferences": { "protect.removeHiddenOnClose": true, "view.zoom": 125, "ui.tools": ["hand", "select"], "nested": { "a": 1 }, "bad name": 1 }, "locked": ["protect.removeHiddenOnClose", 3] },
            "kit.doc": { "preferences": { "secret": "other kit" } } } }"#;
        assert_eq!(
            kit_policy(policy, "kit.pdf"),
            json!({ "preferences": { "protect.removeHiddenOnClose": true, "view.zoom": 125, "ui.tools": ["hand", "select"] }, "locked": ["protect.removeHiddenOnClose"] })
        );
        assert_eq!(
            kit_policy(policy, "kit.sheet"),
            json!({ "preferences": {}, "locked": [] })
        );
        assert_eq!(
            kit_policy("not json", "kit.pdf"),
            json!({ "preferences": {}, "locked": [] })
        );
        assert!(policy_path().ends_with("policy.json"));
    }
}
