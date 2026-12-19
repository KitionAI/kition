// Copied from kition-sdk crates/kition-kdm/tests/common.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
#![allow(dead_code)]

use std::sync::Arc;

use kition_kdm::{KdmState, ObjectId, Origin, Schema};
use serde_json::{Map, Value, json};

pub fn schema() -> Arc<Schema> {
    Arc::new(Schema::parse(include_str!("fixtures/test-schema.json")).expect("test schema parses"))
}

/// Text from Unicode code points. Tests that need multi-byte text (three UTF-8 bytes per ideograph)
/// build it from named code points, so the sources stay ASCII and English-only for hosts that
/// carry this crate (Kition's public repository checks that).
pub fn from_code_points(points: &[u32]) -> String {
    points.iter().map(|&point| char::from_u32(point).unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

/// Two CJK ideographs ("quarter").
pub const QUARTER: [u32; 2] = [0x5B63, 0x5EA6];
/// Two CJK ideographs ("review").
pub const REVIEW: [u32; 2] = [0x56DE, 0x987E];
/// One CJK ideograph ("character").
pub const CHARACTER: [u32; 1] = [0x5B57];

pub fn person() -> Origin {
    Origin::person("user:test")
}

pub fn fields(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// Creates a page and one shape in it; answers `(page, shape)`.
pub fn page_with_shape(kdm_state: &mut KdmState) -> (ObjectId, ObjectId) {
    kdm_state
        .transact(&person(), |tx| {
            let page = tx.create("Page", fields(json!({ "title": "One" })))?;
            let shape = tx.create("Shape", fields(json!({ "kind": "rect", "x": 10, "y": 20 })))?;
            tx.list_insert(&page, "shapes", 0, &shape)?;
            Ok((page, shape))
        })
        .expect("page and shape")
}

/// The test schema's next version: a new `Note` type and a new `caption` text on `Shape`.
pub fn schema_v2() -> Arc<Schema> {
    let mut json: Value = serde_json::from_str(include_str!("fixtures/test-schema.json")).expect("test schema is JSON");
    json["schemaVersion"] = json!(2);
    json["types"]["Shape"]["fields"]["caption"] = json!({ "kind": "text" });
    json["types"]["Note"] = json!({ "fields": { "body": { "kind": "string" } } });
    Arc::new(Schema::parse(&json.to_string()).expect("v2 schema parses"))
}

/// The content of an empty `kit.test` document with the given `kdm` and `schemaVersion`, written
/// by hand.
pub fn raw_snapshot(kdm: i64, schema_version: i64) -> Vec<u8> {
    format!(
        "{{\"kdm\":{kdm},\"kit\":\"kit.test\",\"docId\":\"{}\",\"schemaVersion\":{schema_version},\"objects\":{{\n}}}}\n",
        kition_kdm::DocId::new()
    )
    .into_bytes()
}
