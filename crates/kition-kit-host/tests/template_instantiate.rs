// Copied from kition-sdk crates/kition-kit-host/tests/template_instantiate.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `template.instantiate` (Kit Process Protocol section 5.7, `KitTemplates 1.0`) through a real kit
//! process: the mock kit with `KITION_KIT_MOCK_TEMPLATES=1` lists the feature and answers it with
//! code of its own (`KITION_KIT_MOCK_FILE_KDM_STATE=1` makes its files keep their KDM state), and a
//! host calls it with `HeadlessKit::instantiate`. A template holding a KDM state gives new
//! documents with internal ids of their own; `.mocktpl` is written as the kit's text format with
//! its loss reported; attachments and a kept comments part come back as a package
//! (`kition_package::unpack`); a file of no format of the kit is `template_unsupported`, a damaged
//! package `template_invalid`, and a failed call writes nothing and never replaces a file.
//!
//! Needs the mock kit built (`cargo build -p kition-kit-mock`); skipped locally with a note
//! without it, required in CI.

use std::path::{Path, PathBuf};
use std::time::Duration;

use kition_kit_host::protocol::template::{Lossy, TemplateComments};
use kition_kit_host::{HeadlessKit, LaunchOptions, TemplateOptions};
use kition_package::{Object, PackRequest, pack, unpack};
use serde_json::json;

mod common;

const LIMIT: Duration = Duration::from_secs(20);

fn workspace(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kit-template-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

async fn launch(dir: &Path, env: &[(&str, &str)]) -> Option<HeadlessKit> {
    let Some(mock) = common::workspace_binary("kition-kit-mock") else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return None;
    };
    let mut options = LaunchOptions::new(&mock);
    options.workspace = Some(dir.to_path_buf());
    options.env.extend(env.iter().map(|(name, value)| ((*name).into(), (*value).into())));
    Some(HeadlessKit::launch(options).await.unwrap())
}

const TEMPLATES: (&str, &str) = ("KITION_KIT_MOCK_TEMPLATES", "1");
const FILE_KDM_STATE: (&str, &str) = ("KITION_KIT_MOCK_FILE_KDM_STATE", "1");

fn picture(bytes: &[u8]) -> (String, Object) {
    (kition_kdm::asset::sha256_hex(bytes), Object { bytes: bytes.to_vec(), mime: "image/png".into() })
}

#[tokio::test]
async fn a_template_holding_a_kdm_state_gives_documents_with_ids_of_their_own() {
    let dir = workspace("fork");
    let Some(kit) = launch(&dir, &[TEMPLATES, FILE_KDM_STATE]).await else { return };
    assert!(kit.serves("template.instantiate") && kit.serves("file.identity"), "{}", kit.capabilities());
    let state = kit.create("a.mocktext", "mock.text", LIMIT).await.unwrap();
    let document = state["documentId"].clone();
    let ops = json!([{ "op": "text.insert", "target": "root", "field": "text", "index": 0, "text": "Lease terms" }]);
    let origin = json!({ "kind": "person", "principal": "person:test" });
    kit.request("model.batch", json!({ "documentId": document, "ops": ops, "origin": origin }), LIMIT).await.unwrap();
    kit.request("file.save", json!({ "documentId": document }), LIMIT).await.unwrap();
    kit.request("file.close", json!({ "documentId": document }), LIMIT).await.unwrap();

    let first = kit.instantiate("a.mocktext", "b.mocktext", TemplateOptions::default(), LIMIT).await.unwrap();
    kit.instantiate("a.mocktext", "c.mocktext", TemplateOptions::default(), LIMIT).await.unwrap();
    assert_eq!((first.name.as_str(), first.format.as_str()), ("b.mocktext", "mock.text"));
    assert!(first.lossy.is_empty() && first.assets.copied.is_empty() && first.properties.is_none());
    let mut ids = Vec::new();
    for path in ["a.mocktext", "b.mocktext", "c.mocktext"] {
        ids.push(kit.identity(path, LIMIT).await.unwrap().doc_id.expect("each file keeps a KDM state"));
        assert!(std::fs::read_to_string(dir.join(path)).unwrap().starts_with("Lease terms"));
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3, "the template and each new document carry their own internal id (TI1)");
    kit.shutdown(Duration::from_secs(5)).await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_template_format_with_attachments_and_kept_comments_comes_back_as_a_package() {
    let dir = workspace("package");
    let Some(kit) = launch(&dir, &[TEMPLATES]).await else { return };
    std::fs::write(dir.join("lease.mocktpl"), "Terms\nMACRO\nEnd").unwrap();
    let made = kit.instantiate("lease.mocktpl", "flat.mocktext", TemplateOptions::default(), LIMIT).await.unwrap();
    assert_eq!(made.format, "mock.text");
    assert_eq!(made.lossy, vec![Lossy { code: "macros_dropped".into(), detail: "A mock document has no macros; they were left out.".into() }]);
    assert_eq!(std::fs::read_to_string(dir.join("flat.mocktext")).unwrap(), "Terms\nEnd");

    let (logo, logo_object) = picture(b"logo");
    let (photo, photo_object) = picture(b"photo");
    let absent = "f".repeat(64);
    let body = format!("Head kition-asset:{logo} kition-asset:{photo} kition-asset:{absent}");
    let part = serde_json::to_vec(&json!({
        "format": "kition-comments/1", "role": "home", "file": { "sha256": "0".repeat(64) },
        "threads": [{ "id": "thread:1", "anchor": { "ids": ["root"] }, "resolved": false, "comments": [{ "id": "comment:1", "author": "Ada", "body": "Check." }] }]
    }))
    .unwrap();
    let template = pack(&PackRequest {
        kit: "kit.mock",
        file_name: "head.mocktpl",
        document: body.as_bytes(),
        comments: Some(&part),
        objects: vec![(&logo, &logo_object)],
    })
    .unwrap();
    std::fs::write(dir.join("head.mocktpl"), template).unwrap();
    let extra =
        pack(&PackRequest { kit: "kit.mock", file_name: "x.mocktext", document: b"", comments: None, objects: vec![(&photo, &photo_object)] })
            .unwrap();
    std::fs::write(dir.join("pictures.zip"), extra).unwrap();
    let options = TemplateOptions { comments: Some(TemplateComments::Keep), assets: Some("pictures.zip"), ..TemplateOptions::default() };
    let made = kit.instantiate("head.mocktpl", "letter.mocktext", options, LIMIT).await.unwrap();
    assert_eq!(made.assets.copied.len(), 2);
    assert_eq!(made.assets.missing.iter().map(|asset| asset.asset.clone()).collect::<Vec<_>>(), vec![format!("kition-asset:{absent}")]);
    let written = unpack(&std::fs::read(dir.join("letter.mocktext")).unwrap()).unwrap().expect("a package (section 5.7)");
    assert_eq!(written.document, body.as_bytes());
    assert_eq!(written.objects.len(), 2);
    assert!(written.comments.is_some(), "a kept home comments part goes with the new document");
    let dropped = kit.instantiate("head.mocktpl", "plain.mocktext", TemplateOptions::default(), LIMIT).await.unwrap();
    let written = unpack(&std::fs::read(dir.join("plain.mocktext")).unwrap()).unwrap().expect("the logo still makes it a package");
    assert_eq!((written.comments, dropped.assets.copied.len(), dropped.assets.missing.len()), (None, 1, 2), "comments dropped by default (TI5)");
    kit.shutdown(Duration::from_secs(5)).await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_failed_instantiation_writes_nothing_and_names_its_reason() {
    let dir = workspace("fails");
    let Some(kit) = launch(&dir, &[TEMPLATES]).await else { return };
    std::fs::write(dir.join("notes.txt"), "not the kit's").unwrap();
    std::fs::write(
        dir.join("broken.mocktpl"),
        pack(&PackRequest { kit: "kit.other", file_name: "x.mocktpl", document: b"x", comments: None, objects: Vec::new() }).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("lease.mocktpl"), "Terms").unwrap();
    std::fs::write(dir.join("taken.mocktext"), "someone else's").unwrap();
    let unsupported = kit.instantiate("notes.txt", "one.mocktext", TemplateOptions::default(), LIMIT).await.unwrap_err();
    assert_eq!(unsupported.reason(), Some("template_unsupported"), "{unsupported}");
    assert_eq!(unsupported.rpc().map(|error| error.code), Some(-32050));
    let invalid = kit.instantiate("broken.mocktpl", "two.mocktext", TemplateOptions::default(), LIMIT).await.unwrap_err();
    assert_eq!(invalid.reason(), Some("template_invalid"), "{invalid}");
    assert_eq!(invalid.rpc().map(|error| error.code), Some(-32051));
    assert!(
        kit.instantiate("lease.mocktpl", "taken.mocktext", TemplateOptions::default(), LIMIT).await.is_err(),
        "a create handle never replaces a file"
    );
    assert_eq!(std::fs::read(dir.join("taken.mocktext")).unwrap(), b"someone else's");
    assert!(!dir.join("one.mocktext").exists() && !dir.join("two.mocktext").exists());
    kit.shutdown(Duration::from_secs(5)).await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_kit_without_the_feature_answers_method_not_found() {
    let dir = workspace("undeclared");
    let Some(kit) = launch(&dir, &[]).await else { return };
    assert!(!kit.serves("template.instantiate"), "{}", kit.capabilities());
    std::fs::write(dir.join("a.mocktext"), "text").unwrap();
    let refused = kit.instantiate("a.mocktext", "b.mocktext", TemplateOptions::default(), LIMIT).await.unwrap_err();
    assert_eq!(refused.rpc().map(|error| error.code), Some(-32601), "{refused}");
    assert!(!dir.join("b.mocktext").exists());
    kit.shutdown(Duration::from_secs(5)).await;
    let _ = std::fs::remove_dir_all(dir);
}
