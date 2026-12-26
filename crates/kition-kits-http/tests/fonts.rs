//! The fonts of the computer, lent to the kit editors: `/kits/fonts` over a source of one font file.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use kition_http::AuthConfig;
use kition_kit_host::fonts::{FontFace, FontSource};
use kition_kit_process_protocol::types::{FontFamilyEntry, FontUse};
use kition_kits::KitManager;
use kition_kits_http::{KitsState, router};
use kition_store::Db;
use serde_json::{Value, json};
use tower::ServiceExt;

/// A computer with one font file of two weights.
struct OneFont(PathBuf);

impl FontSource for OneFont {
    fn families(&self) -> Vec<FontFamilyEntry> {
        vec![FontFamilyEntry {
            font_family: "Mock Serif".into(),
            local_names: vec!["Mock Serif Local".into(), "Mock Serif Also".into()],
        }]
    }

    fn faces(&self, wanted: &FontUse) -> Vec<FontFace> {
        let face = |weight, index| FontFace {
            path: self.0.clone(),
            font_family: "Mock Serif".into(),
            weight,
            italic: false,
            index,
        };
        if wanted.font_family == "Mock Serif" {
            vec![face(400, 0), face(700, 1)]
        } else {
            Vec::new()
        }
    }
}

fn app(kits: KitManager) -> Router {
    router(KitsState {
        auth: AuthConfig {
            db: Db::open_in_memory().unwrap(),
        },
        kits,
    })
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Vec<u8>) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, bytes.to_vec())
}

/// The `data` of a JSON answer, valid against `def` of `contracts/runtime/kits.schema.json`.
fn data((status, bytes): (StatusCode, Vec<u8>), def: &str) -> Value {
    assert_eq!(status, StatusCode::OK);
    let answer: Value = serde_json::from_slice(&bytes).unwrap();
    let mut schema: Value =
        serde_json::from_str(include_str!("../../../contracts/runtime/kits.schema.json")).unwrap();
    schema["$ref"] = json!(format!("#/$defs/{def}"));
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(
        validator.is_valid(&answer["data"]),
        "{def}: {}",
        answer["data"]
    );
    answer["data"].clone()
}

#[tokio::test]
async fn a_kit_editor_is_lent_the_fonts_of_the_computer() {
    let dir = tempfile::tempdir().unwrap();
    let font = dir.path().join("serif.ttc");
    std::fs::write(&font, b"a font file").unwrap();
    let app_with = app(KitManager::new(None, Vec::new()).with_fonts(Arc::new(OneFont(font))));
    let uses = |family: &str| Some(json!({ "fontFamilies": [{ "fontFamily": family }] }));

    let missing = call(&app_with, "GET", "/kits/fonts/font1", None).await;
    assert_eq!(
        missing.0,
        StatusCode::NOT_FOUND,
        "nothing is lent before a match"
    );
    let list = call(&app_with, "GET", "/kits/fonts", None).await;
    assert_eq!(
        data(list, "fontList")["fontFamilies"],
        json!([{
            "fontFamily": "Mock Serif",
            "localName": "Mock Serif Local",
            "localNames": ["Mock Serif Local", "Mock Serif Also"],
        }]),
        "a kit that reads one name has it, and one that reads all has all"
    );
    let answer = call(&app_with, "POST", "/kits/fonts/match", uses("Mock Serif")).await;
    let faces = data(answer, "fontMatch")["faces"].clone();
    let named: Vec<_> = faces
        .as_array()
        .unwrap()
        .iter()
        .map(|face| (face["font"].clone(), face["weight"].clone()))
        .collect();
    assert_eq!(
        named,
        [(json!("font1"), json!(400)), (json!("font1"), json!(700))],
        "one file, named without its path"
    );
    assert_eq!(
        call(&app_with, "GET", "/kits/fonts/font1", None).await,
        (StatusCode::OK, b"a font file".to_vec())
    );
    let other = call(&app_with, "GET", "/kits/fonts/serif.ttc", None).await;
    assert_eq!(other.0, StatusCode::NOT_FOUND);

    let none = app(KitManager::new(None, Vec::new()));
    assert_eq!(
        data(call(&none, "GET", "/kits/fonts", None).await, "fontList"),
        json!({ "fontFamilies": [] })
    );
    let answer = call(&none, "POST", "/kits/fonts/match", uses("Mock Serif")).await;
    assert_eq!(data(answer, "fontMatch"), json!({ "faces": [] }));
}
