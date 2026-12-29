//! The `/kits` routes against the mock kit: open a workspace file, edit it as a person and as
//! the agent, see the change version move, save, and stay inside the workspace.
//!
//! The mock kit executable is built with the workspace (`cargo test --workspace`); when it is
//! missing the tests say so and pass, except on CI, where they fail.

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use kition_http::AuthConfig;
use kition_kits::{Caller, KitAgent, KitDefinition, KitManager};
use kition_kits_http::{KitsState, Saves, router};
use kition_store::Db;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

#[rustfmt::skip] // synced from kition-sdk, in its format
#[path = "../../kition-kits/tests/support/binary.rs"]
mod binary;

use binary::mock_binary;

static MOCK: KitDefinition = KitDefinition {
    id: "kit.mock",
    name: "Mock kit",
    extensions: &["mocktext"],
    views: &[],
    creates: &[("mocktext", "mock.text")],
    base_name: "Untitled Mock kit",
    exports: &["mockout"],
    executable: None,
    protocol: Some("kition-kit/1"),
    version: "0.0.0",
    manifest: "{}",
    guide: None,
    checks: None,
    outline: None,
    agent: KitAgent {
        prefix: "mock",
        drafts: true,
        object_model: true,
        batch: true,
        create_size: true,
        noun: "mock document",
        formats: ".mocktext",
        reports: "its text",
        covers: "text edits",
        queries: "`append`",
        command: "text.append",
        use_for: None,
        render: None,
        parts: None,
        on_ranges: false,
        values: &[],
        editor_only: &[],
        export: None,
    },
};

struct Fixture {
    app: Router,
    kits: KitManager,
    dir: tempfile::TempDir,
}

fn fixture() -> Option<Fixture> {
    let Some(binary) = mock_binary() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return None;
    };
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::create_dir_all(dir.path().join("art")).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(dir.path().join("art/note.mocktext"), "hello")
        .unwrap_or_else(|err| panic!("{err}"));
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(&MOCK, Some(binary))]);
    let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
    let auth = AuthConfig { db };
    let app = router(KitsState {
        auth,
        kits: kits.clone(),
        saves: Saves::default(),
    });
    Some(Fixture { app, kits, dir })
}

/// Validates a response against one `$defs` entry of `contracts/runtime/kits.schema.json`.
fn check_contract(def: &str, instance: &Value) {
    let mut schema: Value =
        serde_json::from_str(include_str!("../../../contracts/runtime/kits.schema.json"))
            .unwrap_or_else(|err| panic!("{err}"));
    schema["$ref"] = json!(format!("#/$defs/{def}"));
    let validator = jsonschema::validator_for(&schema).unwrap_or_else(|err| panic!("{err}"));
    let errors: Vec<String> = validator
        .iter_errors(instance)
        .map(|error| format!("{error} at {}", error.instance_path()))
        .collect();
    assert!(
        errors.is_empty(),
        "{def}: {}\n{instance}",
        errors.join("; ")
    );
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap_or_else(|err| panic!("{err}"));
    let response = app
        .clone()
        .oneshot(request)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "raw": bytes.len() }));
    (status, value)
}

#[tokio::test]
async fn opens_edits_and_saves_a_workspace_file() {
    let Some(f) = fixture() else { return };
    let (status, listed) = call(&f.app, "GET", "/kits", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["data"]["kits"][0]["installed"], true, "{listed}");
    check_contract("kitList", &listed["data"]);

    let (status, opened) = call(
        &f.app,
        "POST",
        "/kits/documents",
        Some(json!({ "path": "art/note.mocktext" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    let doc = &opened["data"];
    check_contract("documentView", doc);
    assert_eq!(doc["path"], "art/note.mocktext");
    assert_eq!(doc["dirty"], false);
    assert_eq!(doc["details"]["text"], "hello");
    let id = doc["documentId"].as_str().unwrap_or_default().to_owned();
    let base = format!("/kits/kit.mock/documents/{id}");

    let (status, executed) = call(
        &f.app,
        "POST",
        &format!("{base}/commands"),
        Some(json!({ "command": "text.append", "params": { "text": "!" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{executed}");
    assert_eq!(executed["data"]["changed"], true);
    check_contract("executeResult", &executed["data"]);
    assert_eq!(executed["data"]["document"]["dirty"], true);
    assert_eq!(executed["data"]["document"]["details"]["text"], "hello!");

    // The agent edits the same document over its own connection; the tab sees a new version.
    let before = executed["data"]["document"]["version"]
        .as_u64()
        .unwrap_or_default();
    let agent = f
        .kits
        .open(Caller::Agent, "art/note.mocktext")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(agent.document_id, id, "the agent shares the open document");
    f.kits
        .execute(
            Caller::Agent,
            "kit.mock",
            &id,
            "text.append",
            serde_json::Map::from_iter([("text".into(), json!("?"))]),
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let (_, refreshed) = call(&f.app, "GET", &base, None).await;
    assert!(
        refreshed["data"]["version"].as_u64().unwrap_or_default() > before,
        "{refreshed}"
    );
    assert_eq!(refreshed["data"]["details"]["text"], "hello!?");

    let (status, preview) = call(&f.app, "GET", &format!("{base}/preview?maxSize=64"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        preview["raw"].as_u64().unwrap_or_default() > 8,
        "a PNG body"
    );

    let (status, saved) = call(&f.app, "POST", &format!("{base}/save"), None).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["data"]["dirty"], false);
    let text = std::fs::read_to_string(f.dir.path().join("art/note.mocktext"))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(text, "hello!?");

    let (status, _) = call(&f.app, "DELETE", &base, None).await;
    assert_eq!(status, StatusCode::OK);
    f.kits.shutdown().await;
}

#[tokio::test]
async fn creates_untitled_documents_with_unused_names() {
    let Some(f) = fixture() else { return };
    let (status, created) = call(
        &f.app,
        "POST",
        "/kits/documents/new",
        Some(json!({ "folder": "art", "extension": "mocktext" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    check_contract("documentView", &created["data"]);
    assert_eq!(created["data"]["path"], "art/Untitled Mock kit.mocktext");
    assert_eq!(created["data"]["dirty"], false);
    assert!(
        f.dir
            .path()
            .join("art/Untitled Mock kit.mocktext")
            .is_file()
    );
    let (_, second) = call(
        &f.app,
        "POST",
        "/kits/documents/new",
        Some(json!({ "folder": "art", "extension": "mocktext" })),
    )
    .await;
    assert_eq!(second["data"]["path"], "art/Untitled Mock kit 2.mocktext");
    let (status, _) = call(
        &f.app,
        "POST",
        "/kits/documents/new",
        Some(json!({ "folder": "missing", "extension": "mocktext" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &f.app,
        "POST",
        "/kits/documents/new",
        Some(json!({ "extension": "exe" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &f.app,
        "POST",
        "/kits/documents/new",
        Some(json!({ "extension": "mocktext", "width": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    f.kits.shutdown().await;
}

#[tokio::test]
async fn in_page_editors_save_kit_files_inside_the_workspace() {
    let Some(f) = fixture() else { return };
    let put = |uri: &str| {
        let request = Request::builder()
            .method("PUT")
            .uri(uri)
            .header("content-type", "application/octet-stream")
            .body(Body::from("saved"))
            .unwrap_or_else(|err| panic!("{err}"));
        let app = f.app.clone();
        async move {
            app.oneshot(request)
                .await
                .unwrap_or_else(|err| panic!("{err}"))
                .status()
        }
    };
    assert_eq!(
        put("/kits/files?path=art/note.mocktext&document=art/note.mocktext").await,
        StatusCode::OK
    );
    // An export is written once, as a new file, and never over an existing one.
    assert_eq!(
        put("/kits/files?path=art/note.mockout").await,
        StatusCode::OK
    );
    assert_eq!(
        put("/kits/files?path=art/note.mockout").await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("art/note.mocktext")).unwrap_or_default(),
        "saved"
    );
    // No kit edits a .txt; a path out of the workspace or into a hidden folder is not allowed
    // (KHP A29).
    for (path, status) in [
        ("art/note.txt", StatusCode::BAD_REQUEST),
        ("../x.mocktext", StatusCode::FORBIDDEN),
        ("attachments/.hidden/x.mockout", StatusCode::FORBIDDEN),
        // The same escapes spelled other ways: climbing from inside, percent-encoded, absolute,
        // and into Kition's own store.
        ("art/../../x.mockout", StatusCode::FORBIDDEN),
        ("%2e%2e%2fx.mockout", StatusCode::FORBIDDEN),
        ("art%2f..%2f..%2fx.mockout", StatusCode::FORBIDDEN),
        ("/tmp/kition-escape.mockout", StatusCode::FORBIDDEN),
        (".kition/data/x.mockout", StatusCode::FORBIDDEN),
    ] {
        assert_eq!(
            put(&format!("/kits/files?path={path}")).await,
            status,
            "{path}"
        );
    }
    // A new file may start its own folders (an image pasted into a note goes to the note's
    // attachments folder); a save never does: it writes over its document where it is.
    assert_eq!(
        put("/kits/files?path=attachments/art/note.mocktext/x.mockout").await,
        StatusCode::OK
    );
    assert!(
        f.dir
            .path()
            .join("attachments/art/note.mocktext/x.mockout")
            .is_file()
    );
    assert_eq!(
        put("/kits/files?path=missing/x.mocktext&document=missing/x.mocktext").await,
        StatusCode::BAD_REQUEST
    );
    assert!(!f.dir.path().join("missing").exists());
    // Never through a link out of the workspace: not allowed (KHP A29), even for a new file.
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        std::os::unix::fs::symlink(outside.path(), f.dir.path().join("out"))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            put("/kits/files?path=out/new/x.mockout").await,
            StatusCode::FORBIDDEN
        );
        assert!(!outside.path().join("new").exists());
        // Nor a save over a document that is a link to a file outside the workspace.
        let target = outside.path().join("victim.mocktext");
        std::fs::write(&target, "outside").unwrap_or_else(|err| panic!("{err}"));
        std::os::unix::fs::symlink(&target, f.dir.path().join("art/link.mocktext"))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            put("/kits/files?path=art/link.mocktext&document=art/link.mocktext").await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap_or_default(),
            "outside"
        );
    }
    for escaped in ["x.mockout", "kition-escape.mockout"] {
        assert!(
            !f.dir
                .path()
                .parent()
                .is_some_and(|parent| parent.join(escaped).exists()),
            "{escaped}"
        );
    }
    assert!(!std::path::Path::new("/tmp/kition-escape.mockout").exists());
}

/// A second kit, so that one kit's editor can try to write another kit's file.
static OTHER: KitDefinition = KitDefinition {
    id: "kit.other",
    name: "Other kit",
    extensions: &["mockpic"],
    views: &[],
    creates: &[],
    base_name: "Untitled Other kit",
    exports: &[],
    executable: None,
    protocol: Some("kition-kit/1"),
    version: "0.0.0",
    manifest: "{}",
    guide: None,
    checks: None,
    outline: None,
    agent: KitAgent {
        prefix: "other",
        drafts: true,
        object_model: true,
        batch: true,
        create_size: true,
        noun: "other document",
        formats: ".mockpic",
        reports: "its picture",
        covers: "nothing",
        queries: "nothing",
        command: "picture.noop",
        use_for: None,
        render: None,
        parts: None,
        on_ranges: false,
        values: &[],
        editor_only: &[],
        export: None,
    },
};

/// `PUT /kits/files` with `body`, answering the status.
async fn put_file(app: &Router, uri: &str, body: &'static str) -> StatusCode {
    let request = Request::builder()
        .method("PUT")
        .uri(uri)
        .header("content-type", "application/octet-stream")
        .body(Body::from(body))
        .unwrap_or_else(|err| panic!("{err}"));
    app.clone()
        .oneshot(request)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .status()
}

#[tokio::test]
async fn an_in_page_save_writes_only_the_document_it_names() {
    // No kit process runs: the route needs only the kits' formats and the workspace.
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::create_dir_all(dir.path().join("art")).unwrap_or_else(|err| panic!("{err}"));
    for name in [
        "art/note.mocktext",
        "art/other.mocktext",
        "art/cover.mockpic",
    ] {
        std::fs::write(dir.path().join(name), "original").unwrap_or_else(|err| panic!("{err}"));
    }
    let kits = KitManager::new(
        Some(dir.path().to_path_buf()),
        vec![(&MOCK, None), (&OTHER, None)],
    );
    let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
    let auth = AuthConfig { db };
    let app = router(KitsState {
        auth,
        kits,
        saves: Saves::default(),
    });
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap_or_default();

    // A save names the document its editor opened; any other target is refused, whatever its kit.
    for uri in [
        "/kits/files?path=art/other.mocktext&document=art/note.mocktext",
        "/kits/files?path=art/cover.mockpic&document=art/note.mocktext",
        "/kits/files?path=art/cover.mockpic&document=art/cover.mocktext",
        "/kits/files?path=art/note.mockout&document=art/note.mockout",
        "/kits/files?path=art/note.txt&document=art/note.txt",
    ] {
        assert_eq!(
            put_file(&app, uri, "taken").await,
            StatusCode::BAD_REQUEST,
            "{uri}"
        );
    }
    // Without a document, a write makes a new file and never replaces one, of any kit.
    for uri in [
        "/kits/files?path=art/other.mocktext",
        "/kits/files?path=art/cover.mockpic",
        "/kits/files?path=art/note.mocktext",
    ] {
        assert_eq!(
            put_file(&app, uri, "taken").await,
            StatusCode::BAD_REQUEST,
            "{uri}"
        );
    }
    for name in [
        "art/note.mocktext",
        "art/other.mocktext",
        "art/cover.mockpic",
    ] {
        assert_eq!(read(name), "original", "{name}");
    }

    assert_eq!(
        put_file(
            &app,
            "/kits/files?path=art/note.mocktext&document=art/note.mocktext",
            "saved"
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(read("art/note.mocktext"), "saved");
    assert_eq!(
        put_file(&app, "/kits/files?path=art/new.mocktext", "made").await,
        StatusCode::OK
    );
    assert_eq!(read("art/new.mocktext"), "made");
    assert_eq!(
        put_file(&app, "/kits/files?path=art/new.mocktext", "again").await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(read("art/new.mocktext"), "made");
}

/// A first save keeps a copy of the file as it was; one that gives the file a password keeps none,
/// because that copy could be read without the password.
#[tokio::test]
async fn a_save_that_protects_a_file_keeps_no_copy_of_it_in_the_clear() {
    for (flag, copies) in [("", 1), ("&protects=true", 0)] {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(dir.path().join("note.mocktext"), "in the clear")
            .unwrap_or_else(|err| panic!("{err}"));
        let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(&MOCK, None)]);
        let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
        let auth = AuthConfig { db };
        let app = router(KitsState {
            auth,
            kits,
            saves: Saves::default(),
        })
        .layer(axum::Extension(kition_http::gate::Access::Token));
        let save = format!("/kits/files?path=note.mocktext&document=note.mocktext{flag}");
        assert_eq!(put_file(&app, &save, "locked").await, StatusCode::OK);

        let mut folders = vec![dir.path().join(".kition")];
        let mut found = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    folders.push(entry.path());
                } else if std::fs::read(entry.path()).is_ok_and(|bytes| bytes == b"in the clear") {
                    found += 1;
                }
            }
        }
        assert_eq!(found, copies, "{flag}");
    }
}

/// This runtime has one thread: it goes on while a save waits, and the save answers when it is done.
/// A save whose request is gone goes on as well, and `Saves::end` waits for it.
#[tokio::test]
async fn a_save_that_waits_for_the_disk_holds_up_no_other_request() {
    const NOTE: &str = "art/note.mocktext";
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::create_dir_all(dir.path().join("art")).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(dir.path().join(NOTE), "original").unwrap_or_else(|err| panic!("{err}"));
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(&MOCK, None)]);
    let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
    let auth = AuthConfig { db };
    let saves = Saves::default();
    let app = router(KitsState {
        auth,
        kits,
        saves: saves.clone(),
    })
    .layer(axum::Extension(kition_http::gate::Access::Token));
    let save = format!("/kits/files?path={NOTE}&document={NOTE}");
    assert_eq!(put_file(&app, &save, "first").await, StatusCode::OK);

    let files = json!({ "read": ["mocktext"], "create": ["mocktext"] });
    let session = json!({ "kit": "kit.mock", "document": NOTE, "files": files });
    let (status, opened) = call(&app, "POST", "/kits/grants/sessions", Some(session)).await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    let session = opened["data"]["session"].as_str().unwrap_or_default();
    let write = json!({ "session": session, "path": NOTE, "kind": "file", "rights": ["read", "write"], "flow": "pick" });
    let (status, granted) = call(&app, "POST", "/kits/grants", Some(write)).await;
    assert_eq!(status, StatusCode::OK, "{granted}");
    let text = |key: &str| granted["data"][key].as_str().unwrap_or_default().to_owned();
    let granted = format!(
        "/kits/grants/{}/content?session={session}&offset=0&final=true&expected={}",
        text("handle"),
        text("version").replace('"', "%22")
    );

    // The last step of a save records the file as Kition's own, under this lock.
    let originals = std::fs::read_dir(dir.path().join(".kition/data"))
        .unwrap_or_else(|err| panic!("{err}"))
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.join("originals.json").is_file())
        .unwrap_or_else(|| panic!("the first save recorded nothing"));
    let lock = std::path::PathBuf::from(format!("{}.originals.lock", originals.display()));
    let read = || std::fs::read_to_string(dir.path().join(NOTE)).unwrap_or_default();
    let long = std::time::Duration::from_secs(10);
    for (uri, bytes, abandoned) in [
        (granted, "second", false),
        (save.clone(), "third", false),
        (save.clone(), "fourth", true),
    ] {
        std::fs::write(&lock, "").unwrap_or_else(|err| panic!("{err}"));
        let saving = tokio::spawn({
            let app = app.clone();
            let uri = uri.clone();
            async move { put_file(&app, &uri, bytes).await }
        });
        // The new bytes are in place: the save is at its last step, which waits.
        let written = async {
            while read() != bytes {
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        };
        assert!(tokio::time::timeout(long, written).await.is_ok(), "{uri}");
        let (status, _) = call(&app, "GET", "/kits", None).await;
        assert_eq!(status, StatusCode::OK, "answered while the save waits");
        assert!(!saving.is_finished(), "{uri} was answered before its end");
        if abandoned {
            saving.abort();
            assert!(saving.await.is_err_and(|error| error.is_cancelled()));
            assert!(!saves.end(std::time::Duration::ZERO).await, "it goes on");
            std::fs::remove_file(&lock).unwrap_or_else(|err| panic!("{err}"));
        } else {
            std::fs::remove_file(&lock).unwrap_or_else(|err| panic!("{err}"));
            let status = tokio::time::timeout(long, saving).await;
            assert!(matches!(status, Ok(Ok(StatusCode::OK))), "{uri}");
        }
        assert!(saves.end(long).await);
        let list = std::fs::read_to_string(originals.join("originals.json")).unwrap_or_default();
        let sha256: String = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert!(list.contains(&sha256), "the last step was done: {list}");
        assert_eq!(read(), bytes);
    }

    // A runtime that stops waits for the save under way, and begins no other one.
    std::fs::write(&lock, "").unwrap_or_else(|err| panic!("{err}"));
    let last = tokio::spawn({
        let (app, save) = (app.clone(), save.clone());
        async move { put_file(&app, &save, "fifth").await }
    });
    let written = async {
        while read() != "fifth" {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
    };
    assert!(tokio::time::timeout(long, written).await.is_ok());
    let closed = tokio::spawn(async move { saves.close().await });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let late = put_file(&app, &save, "too late").await;
    assert_eq!(late, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!closed.is_finished(), "it did not wait for the save");
    std::fs::remove_file(&lock).unwrap_or_else(|err| panic!("{err}"));
    assert!(matches!(
        tokio::time::timeout(long, closed).await,
        Ok(Ok(()))
    ));
    assert!(matches!(last.await, Ok(StatusCode::OK)));
    assert_eq!(read(), "fifth");
}

#[tokio::test]
async fn rejects_paths_outside_the_workspace_and_unknown_kits() {
    let Some(f) = fixture() else { return };
    // A hidden file is refused like a missing one, so its existence cannot be probed (KHP A29).
    std::fs::create_dir_all(f.dir.path().join(".secret")).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(f.dir.path().join(".secret/a.mocktext"), "x")
        .unwrap_or_else(|err| panic!("{err}"));
    for path in [".secret/a.mocktext", ".secret/missing.mocktext"] {
        let (status, body) = call(
            &f.app,
            "POST",
            "/kits/documents",
            Some(json!({ "path": path })),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        assert_eq!(body["data"]["reason"], "not_allowed", "{path}: {body}");
    }
    // Out of the workspace is not allowed (KHP A29), an absolute path included; a backslash is no
    // workspace path at all.
    for (path, expected) in [
        ("../escape.mocktext", StatusCode::FORBIDDEN),
        ("art/../../x.mocktext", StatusCode::FORBIDDEN),
        ("/etc/passwd.mocktext", StatusCode::FORBIDDEN),
        ("art\\note.mocktext", StatusCode::BAD_REQUEST),
    ] {
        let (status, body) = call(
            &f.app,
            "POST",
            "/kits/documents",
            Some(json!({ "path": path })),
        )
        .await;
        assert_eq!(status, expected, "{path}: {body}");
    }
    let (status, _) = call(
        &f.app,
        "POST",
        "/kits/documents",
        Some(json!({ "path": "art/missing.mocktext" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &f.app,
        "POST",
        "/kits/documents",
        Some(json!({ "path": "art/note.txt" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(&f.app, "GET", "/kits/kit.nope/documents/1", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&f.app, "GET", "/kits/kit.mock/documents/doc-404", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    f.kits.shutdown().await;
}

#[tokio::test]
async fn a_missing_kit_reports_not_installed() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(dir.path().join("a.mocktext"), "x").unwrap_or_else(|err| panic!("{err}"));
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(&MOCK, None)]);
    assert!(!kits.statuses()[0].installed);
    let error = kits
        .open(Caller::User, "a.mocktext")
        .await
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(error.contains("Mock kit is not installed"), "{error}");
    assert!(
        !error.contains("KITION_KIT_"),
        "the person is never told to set a variable: {error}"
    );
}

/// The page makes a file's version of the workspace file service's answer (`Last-Modified` and
/// `Content-Length`), and its save names it: a file another program wrote since is left as it is.
#[tokio::test]
async fn a_save_does_not_replace_a_file_that_changed_since_its_editor_read_it() {
    let Some(f) = fixture() else { return };
    let note = f.dir.path().join("art/note.mocktext");
    let version = || {
        let files = tower_http::services::ServeDir::new(f.dir.path());
        async move {
            let request = Request::builder()
                .method("HEAD")
                .uri("/art/note.mocktext")
                .body(Body::empty())
                .unwrap_or_else(|err| panic!("{err}"));
            let answer = files
                .oneshot(request)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
            let header = |name: &str| {
                let value = answer
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok());
                value.unwrap_or_else(|| panic!("no {name}")).to_owned()
            };
            format!("{}|{}", header("last-modified"), header("content-length"))
        }
    };
    let save = |expected: String| {
        let encoded = expected
            .replace(' ', "%20")
            .replace(',', "%2C")
            .replace('|', "%7C");
        let request = Request::builder()
            .method("PUT")
            .uri(format!(
                "/kits/files?path=art/note.mocktext&document=art/note.mocktext&expected={encoded}"
            ))
            .body(Body::from("mine"))
            .unwrap_or_else(|err| panic!("{err}"));
        let app = f.app.clone();
        async move {
            app.oneshot(request)
                .await
                .unwrap_or_else(|err| panic!("{err}"))
                .status()
        }
    };
    let read = version().await;
    std::fs::write(&note, "another program's work").unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(save(read).await, StatusCode::CONFLICT);
    assert_eq!(
        std::fs::read_to_string(&note).unwrap_or_default(),
        "another program's work"
    );
    let now = version().await;
    assert_eq!(save(now).await, StatusCode::OK);
    // The save may have come in another second than the version before it.
    let saved = version().await;
    let time = saved.split('|').next().unwrap_or_default().to_owned();
    assert_eq!(
        save(saved.replace(&time, "Thu, 01 Jan 1970 00:00:00 GMT")).await,
        StatusCode::CONFLICT
    );
    // An answer without its length leaves the time alone.
    let time = version()
        .await
        .split('|')
        .next()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(save(time).await, StatusCode::OK);
    assert_eq!(std::fs::read_to_string(&note).unwrap_or_default(), "mine");
}
