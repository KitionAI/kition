// Copied from kition-sdk crates/kition-kits/tests/photo.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The runtime against a real `kition-photo` build. Runs only when both are set:
//!
//! ```sh
//! KITION_KIT_PHOTO_BINARY=<kition-photo>/target/debug/kition-photo \
//! KITION_KIT_PHOTO_FIXTURE=<a layered .psd> cargo test -p kition-kits --test photo
//! ```

use std::path::PathBuf;

use base64::Engine as _;

use kition_kits::{Caller, KitManager};
use serde_json::{Map, json};

/// The published manifest of `kit.<name>` (`tests/fixtures/kits/<name>.json`) as a kit.
fn fixture_kit(name: &str) -> &'static kition_kits::KitDefinition {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/kits/{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let manifest = serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    kition_kits::KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
}

fn configured() -> Option<(PathBuf, PathBuf)> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    match (var("KITION_KIT_PHOTO_BINARY"), var("KITION_KIT_PHOTO_FIXTURE")) {
        (Some(binary), Some(fixture)) => Some((binary, fixture)),
        _ => {
            eprintln!("skipped: set KITION_KIT_PHOTO_BINARY and KITION_KIT_PHOTO_FIXTURE");
            None
        }
    }
}

#[tokio::test]
async fn edits_a_real_psd_through_kit_photo() {
    let Some((binary, fixture)) = configured() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::create_dir_all(dir.path().join("art")).unwrap_or_else(|err| panic!("{err}"));
    let target = dir.path().join("art/poster.psd");
    std::fs::copy(&fixture, &target).unwrap_or_else(|err| panic!("{err}"));
    let original = std::fs::read(&target).unwrap_or_else(|err| panic!("{err}"));
    let photo = fixture_kit("photo");
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(photo, Some(binary))]);

    let opened = kits.open(Caller::User, "art/poster.psd").await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(opened.path.as_deref(), Some("art/poster.psd"));
    let layers = |view: &kition_kits::DocumentView| view.details["layers"].as_array().map_or(0, Vec::len);
    let before = layers(&opened);
    println!("opened: {} ({before} layers)", opened.summary);

    let png = kits.preview("kit.photo", &opened.document_id, 256).await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(png.get(..8), Some(&b"\x89PNG\r\n\x1a\n"[..]));

    // The agent finds a command and runs it over its own connection.
    let found = kits.commands(Caller::Agent, "kit.photo", Some(&opened.document_id), Some("new layer")).await.unwrap_or_else(|err| panic!("{err}"));
    assert!(found.iter().any(|command| command.id == "layer.new.layer"), "{found:?}");
    let agent_view = kits.open(Caller::Agent, "art/poster.psd").await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(agent_view.document_id, opened.document_id);
    let executed = kits
        .execute(Caller::Agent, "kit.photo", &opened.document_id, "layer.new.layer", Map::from_iter([("name".into(), json!("Agent layer"))]))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(executed.changed && executed.document.as_ref().unwrap().dirty);
    assert_eq!(layers(executed.document.as_ref().unwrap()), before + 1);

    // A person undoes the agent's step from the tab in the agent's scope (the person's own undo
    // keeps it, KitModel M12a), redoes it, and saves.
    let undone = kits
        .execute(Caller::User, "kit.photo", &opened.document_id, "edit.undo", Map::from_iter([("scope".into(), json!("agent"))]))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(layers(undone.document.as_ref().unwrap()), before);
    kits.execute(Caller::User, "kit.photo", &opened.document_id, "edit.redo", Map::from_iter([("scope".into(), json!("agent"))]))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let saved = kits.save(Caller::User, "kit.photo", &opened.document_id).await.unwrap_or_else(|err| panic!("{err}"));
    assert!(!saved.dirty);
    assert_ne!(std::fs::read(&target).unwrap_or_else(|err| panic!("{err}")), original);

    // A fresh kit sees the saved layer.
    kits.shutdown().await;
    let reopened = kits.open(Caller::User, "art/poster.psd").await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(layers(&reopened), before + 1, "{:?}", reopened.details);
    println!("after save: {}", reopened.summary);

    // A new image from the create menu.
    let created = kits
        .create(
            Caller::User,
            "art",
            "psd",
            Map::from_iter([("width".into(), json!(320)), ("height".into(), json!(200)), ("background".into(), json!("white"))]),
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(created.path.as_deref(), Some("art/Untitled photo.psd"));
    assert_eq!(created.details["width"], 320);
    assert!(dir.path().join("art/Untitled photo.psd").is_file());
    kits.shutdown().await;
}

#[test]
fn photo_create_source_is_offered_for_photo_in_both_tool_modes() {
    let photo = fixture_kit("photo");
    let slide = fixture_kit("slide");
    let binary = std::env::current_exe().unwrap();
    for (unified, kits, name, source) in [
        (false, vec![photo, slide], "photo_create", true),
        (false, vec![photo, slide], "slide_create", false),
        (true, vec![slide, photo], "kit_create", true),
        (true, vec![slide], "kit_create", false),
    ] {
        let manager = KitManager::new(None, kits.into_iter().map(|kit| (kit, Some(binary.clone()))).collect());
        kition_kits::tools::set_unified(unified);
        let spec = kition_kits::tools::offered(&manager).into_iter().find(|tool| tool.name == name).unwrap();
        let field = &spec.input_schema["properties"]["source"];
        assert_eq!(field["type"] == "string", source, "{name}: {field}");
        if source {
            let hint = field["description"].as_str().unwrap().to_lowercase();
            assert!(hint.contains("workspace") && hint.contains("cover") && hint.contains("photo"), "{hint}");
        }
    }
    kition_kits::tools::set_unified(false);
}

#[tokio::test]
async fn photo_create_source_rejects_unconfined_paths() {
    let dir = tempfile::tempdir().unwrap();
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(fixture_kit("photo"), None)]);
    #[cfg(unix)]
    let outside = tempfile::NamedTempFile::new().unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), dir.path().join("escape.png")).unwrap();
    for source in [
        json!("../outside.png"),
        json!(".hidden/image.png"),
        json!(dir.path().join("absolute.png")),
        #[cfg(unix)]
        json!("escape.png"),
    ] {
        let args = json!({"path":"Poster.psd", "source":source});
        let error = kition_kits::tools::call(&kits, "photo_create", &args).await.unwrap().unwrap_err();
        assert_eq!(error.code, kition_kits::tools::ErrorCode::NotAllowed, "{source}: {error:?}");
    }
    std::fs::write(dir.path().join("notes.txt"), "notes").unwrap();
    for source in [json!("missing.png"), json!("notes.txt"), json!(123)] {
        let args = json!({"path":"Poster.psd", "source":source});
        let error = kition_kits::tools::call(&kits, "kit_create", &args).await.unwrap().unwrap_err();
        assert_eq!(error.code, kition_kits::tools::ErrorCode::InvalidParams);
    }
    assert!(!dir.path().join("Poster.psd").exists());
}

#[tokio::test]
async fn photo_create_source_places_before_saving_and_retries_at_the_free_name() {
    let Some(binary) = std::env::var_os("KITION_KIT_PHOTO_BINARY") else { return };
    let dir = tempfile::tempdir().unwrap();
    let art = dir.path().join("art");
    std::fs::create_dir(&art).unwrap();
    let binary = PathBuf::from(binary);
    let manifest = kition_kits::definitions::manifest_beside(&binary).expect("kit.json for the Photo executable");
    let photo = kition_kits::KitDefinition::from_manifest_text(&manifest).unwrap();
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(photo, Some(binary))]);
    std::fs::write(art.join("Poster.psd"), b"existing").unwrap();
    std::fs::write(dir.path().join("still.png"), b"invalid png").unwrap();
    let input = json!({"path":"art/Poster.psd","size":{"width":12,"height":16},"source":"still.png"});
    let failed = kition_kits::tools::call(&kits, "photo_create", &input).await.unwrap();
    assert!(failed.is_err(), "create accepted a corrupt PNG");
    assert_eq!(std::fs::read_dir(&art).unwrap().count(), 1);
    assert!(kits.open_files().await.is_empty(), "failed create left an open document");

    // Synthetic opaque red pixel.
    let png = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC")
        .unwrap();
    std::fs::write(dir.path().join("still.png"), png).unwrap();
    for (tool, written) in [("kit_create", "art/Poster 2.psd"), ("photo_create", "art/Poster 3.psd")] {
        let result = kition_kits::tools::call(&kits, tool, &input).await.unwrap().unwrap().output;
        assert_eq!(result["files"], json!([{"path":written,"created":true}]));
        assert!(result["revision"].is_string());
        assert!(result["document"].get("details").is_none());
        kits.shutdown().await;
        let opened = kits.open(Caller::Agent, written).await.unwrap();
        assert_eq!(opened.details["width"], 12);
        assert_eq!(opened.details["height"], 16);
        let layers = opened.details["layers"].as_array().unwrap();
        let placed = layers.iter().find(|layer| layer["name"] == "still").expect("embedded source layer");
        assert_eq!(placed["kind"], "smart");
        assert_eq!(placed["frame"], json!({"x":-2.0,"y":0.0,"width":16.0,"height":16.0}), "the source covers the portrait canvas");
    }
    let blank = json!({"path":"art/Poster.psd","size":{"width":8,"height":10}});
    let created = kition_kits::tools::call(&kits, "photo_create", &blank).await.unwrap().unwrap().output;
    assert_eq!(created["files"][0]["path"], "art/Poster 4.psd");
    let opened = kits.open(Caller::Agent, "art/Poster 4.psd").await.unwrap();
    assert_eq!(opened.details["layers"].as_array().unwrap().len(), 1);
    assert_eq!(std::fs::read(art.join("Poster.psd")).unwrap(), b"existing");
    kits.shutdown().await;
}
