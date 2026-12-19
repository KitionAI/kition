// Copied from kition-sdk crates/kition-kit-mock/src/raster.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Four opaque pixels in one replaceable tile, for historical-byte and region premises.
use crate::tracks::Edited;
use kition_kdm::{ActorId, DocId, KdmState, ObjectId, Origin, Schema};
use serde_json::{Map, Value, json};
use std::sync::{Arc, LazyLock};

pub static RASTER: LazyLock<bool> = LazyLock::new(|| std::env::var("KITION_KIT_MOCK_ORDER").is_ok_and(|s| s == "raster"));
const SCHEMA: &str = r#"{"kdm":1,"kit":"kit.mock","schemaVersion":1,"root":"Surface","types":{"Surface":{"fields":{"name":{"kind":"string"},"tile":{"kind":"blob","position":true},"raw":{"kind":"json","readOnly":true,"sample":false}}}}}"#;
pub fn schema() -> &'static str {
    SCHEMA
}
fn root() -> ObjectId {
    ObjectId::from_string("surface")
}
pub fn build(text: &str) -> Result<KdmState, String> {
    let file: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let fields = json!({"name":file["name"],"raw":file["pixels"],"tile":{"asset":format!("kition-asset:{}",file["hash"].as_str().unwrap_or_default()),"mime":"application/octet-stream","size":file["pixels"].as_array().unwrap().len()}});
    KdmState::create_with(
        Arc::new(Schema::parse(SCHEMA).map_err(|e| e.to_string())?),
        DocId::new(),
        ActorId::random(),
        &Origin::system("open"),
        |tx| tx.create_with_id("Surface", &root(), fields.as_object().unwrap().clone()).map(|_| ()),
    )
    .map(|(r, ())| r)
    .map_err(|e| e.to_string())
}
pub fn text_of(kdm_state: &KdmState) -> Result<String, String> {
    Ok(json!({"name":kdm_state.get(&root(),"name").map_err(|e|e.to_string())?,"pixels":kdm_state.get(&root(),"raw").map_err(|e|e.to_string())?,"hash":hash(kdm_state)}).to_string())
}
pub fn pixels(kdm_state: &KdmState) -> Vec<u8> {
    kdm_state.get(&root(), "raw").unwrap().as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect()
}
/// The hash the tile's asset reference names.
pub fn hash(kdm_state: &KdmState) -> String {
    hash_of(&kdm_state.get(&root(), "tile").unwrap())
}
/// The hash a blob value (an asset reference) names; empty for anything else.
pub fn hash_of(blob: &Value) -> String {
    blob["asset"].as_str().and_then(kition_kdm::asset::asset_hash_of).unwrap_or_default().to_owned()
}
pub fn index(params: &Value) -> usize {
    params["pick"][1].as_u64().unwrap_or(0) as usize * 2 + params["pick"][0].as_u64().unwrap_or(0) as usize
}
pub fn under(kdm_state: &KdmState, params: &Map<String, Value>) -> Result<Option<Value>, String> {
    if let Some(region) = params.get("region") {
        return Ok(Some(
            json!({"objects":[],"premises":[{"id":"surface","fields":["name"],"positions":[]}],"content":[{"id":"surface","field":"tile","region":region}]}),
        ));
    }
    let hit = pixels(kdm_state).get(index(&json!(params))).is_some_and(|v| *v != 0);
    Ok(Some(
        json!({"objects":if hit {vec!["surface"]}else{vec![]},"premises":[{"id":"surface","fields":["name"],"positions":[]}],"covers":{"fields":["tile"]}}),
    ))
}
pub fn edit(kdm_state: &mut KdmState, command: &str, params: &Map<String, Value>, origin: &Origin) -> Result<Edited, String> {
    if command == "raster.replace" {
        let pixels = params.get("pixels").cloned().ok_or("pixels required")?;
        let hash = params.get("hash").cloned().ok_or("hash required")?;
        kdm_state
            .transact(origin, |tx| {
                tx.set(&root(), "raw", pixels.clone())?;
                tx.set(&root(), "tile", json!({"asset":format!("kition-asset:{}",hash.as_str().unwrap_or_default()),"mime":"application/octet-stream","size":pixels.as_array().map_or(0,Vec::len)}))
            })
            .map_err(|e| e.to_string())?;
        return Ok(Edited { result: None, changed: true, selection: None });
    }
    if !matches!(command, "raster.rename" | "raster.regionRename") {
        return Err(format!("unknown command {command}"));
    }
    if command == "raster.rename" && pixels(kdm_state).get(index(&json!(params))).is_none_or(|v| *v == 0) {
        return Err("no opaque pixel here".into());
    }
    kdm_state.transact(origin, |tx| tx.set(&root(), "name", params.get("name").cloned().unwrap_or(json!("Agent")))).map_err(|e| e.to_string())?;
    Ok(Edited { result: None, changed: true, selection: None })
}
pub fn commands() -> Vec<(&'static str, &'static str, bool, Value)> {
    vec![
        ("raster.replace", "Replace pixel tile", true, json!({"type":"object","properties":{"pixels":{"type":"array"},"hash":{"type":"string"}}})),
        (
            "raster.regionRename",
            "Rename from region content",
            true,
            json!({"type":"object","properties":{"id":{"type":"string","x-khp-role":"targets"},"region":{"type":"array"},"name":{"type":"string"}}}),
        ),
        (
            "raster.rename",
            "Rename by opaque pixel",
            true,
            json!({"type":"object","properties":{"pick":{"type":"array","x-khp-role":"place"},"name":{"type":"string"}}}),
        ),
    ]
}
