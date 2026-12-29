// Copied from kition-sdk crates/kition-kdm/tests/schema_parity.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The Rust and TypeScript schema parsers give one verdict (SDK round 7): every case of
//! `fixtures/schema-parity.json`, and every kit's committed schema checked out beside kition-base,
//! is judged here as `packages/kdm/test/schema-parity.test.ts` judges it in TypeScript.

use std::path::{Path, PathBuf};

use kition_kdm::{KdmError, SHARED_TYPES, Schema, UNITS};
use serde_json::Value;

/// The 16 kits, each a repository `kition-<kit>` beside kition-base.
const KITS: [&str; 16] =
    ["board", "cad", "design", "doc", "film", "html", "mockup", "motion", "music", "note", "pdf", "photo", "scene", "sheet", "slide", "table"];

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/schema-parity.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("schema-parity.json")).expect("schema-parity.json is JSON")
}

/// `base` with the case's `types` entries replaced and its `definitions` added.
fn case_schema(base: &Value, case: &Value) -> Value {
    let mut schema = base.clone();
    if let Some(types) = case["schema"]["types"].as_object() {
        for (name, def) in types {
            schema["types"][name] = def.clone();
        }
    }
    if let Some(definitions) = case["schema"].get("definitions") {
        schema["definitions"] = definitions.clone();
    }
    schema
}

/// The committed schema of a kit checked out beside kition-base, where the kit keeps one.
fn kit_schema(root: &Path, kit: &str) -> Option<PathBuf> {
    let repo = root.join(format!("kition-{kit}"));
    [
        repo.join("crates/kdm/kdm-model/model/schema.json"),
        repo.join(format!("crates/kition-{kit}-kit/model/schema.json")),
        repo.join("model/schema.json"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

#[test]
fn the_shared_types_and_units_are_the_fixtures() {
    let fixture = fixture();
    let words = |key: &str| fixture[key].as_array().expect(key).iter().map(|word| word.as_str().expect(key).to_owned()).collect::<Vec<_>>();
    assert_eq!(SHARED_TYPES.to_vec(), words("sharedTypes"));
    assert_eq!(UNITS.to_vec(), words("units"));
}

#[test]
fn every_case_has_its_verdict() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 30);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let parsed = Schema::parse(&case_schema(&fixture["base"], case).to_string());
        match (case["verdict"].as_str(), parsed) {
            (Some("ok"), Ok(_)) => {}
            (Some("refused"), Err(KdmError::Schema(message))) => {
                if let Some(expected) = case["message"].as_str() {
                    assert_eq!(message, expected, "{name}");
                }
            }
            (verdict, parsed) => panic!("{name}: expected {verdict:?}, got {parsed:?}"),
        }
    }
}

#[test]
fn every_kit_schema_beside_the_sdk_parses() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for kit in KITS {
        let Some(path) = kit_schema(&root, kit) else { continue };
        let text = std::fs::read_to_string(&path).expect("schema");
        if let Err(error) = Schema::parse(&text) {
            panic!("kit {kit} ({}): {error}", path.display());
        }
    }
}
