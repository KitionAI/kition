//! `POST /mcp/kits`: Kition's kit tools as an MCP server over Streamable HTTP, as DeepSeek
//! Harness's `dsh-mcp-client` and other MCP clients reach a running Kition.

use std::path::PathBuf;

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use kition_http::AuthConfig;
use kition_kits::{Caller, KitDefinition, KitManager};
use kition_kits_http::{KitsState, Saves, router};
use kition_store::Db;
use serde_json::{Value, json};
use tower::ServiceExt;

fn app(kits: KitManager) -> Router {
    let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
    router(KitsState {
        auth: AuthConfig { db },
        kits,
        saves: Saves::default(),
    })
}

async fn post(app: &Router, message: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri("/mcp/kits")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(Body::from(message.to_string()))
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
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn speaks_mcp_over_http() {
    let app = app(KitManager::new(None, Vec::new()));
    let (status, init) = post(&app, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        init["result"]["capabilities"]["tools"]["listChanged"],
        false
    );
    let (status, body) = post(
        &app,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;
    assert_eq!((status, body), (StatusCode::ACCEPTED, Value::Null));
    assert_eq!(
        post(&app, json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
            .await
            .1["result"],
        json!({})
    );
    assert_eq!(
        post(
            &app,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })
        )
        .await
        .1["result"]["tools"],
        json!([]),
        "no kit is installed"
    );
}

/// The executable of the kit `name`, when it is built in the sibling kit checkout or named by its
/// environment variable, with the kit its `kit.json` declares.
fn real_kit(name: &str) -> Option<(PathBuf, &'static KitDefinition)> {
    let variable = format!("KITION_KIT_{}_BINARY", name.to_uppercase());
    let named = std::env::var_os(variable).filter(|value| !value.is_empty());
    let binary = named.map(PathBuf::from).or_else(|| {
        let sibling = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../../kition-{name}/target/debug/kition-{name}{}",
            std::env::consts::EXE_SUFFIX
        ));
        sibling.is_file().then_some(sibling)
    });
    let found = binary.and_then(|binary| {
        let manifest = kition_kits::definitions::manifest_beside(&binary)?;
        Some((binary, KitDefinition::from_manifest_text(&manifest).ok()?))
    });
    if found.is_none() {
        // CI fetches the pinned kits and sets KITION_REQUIRE_KITS=1 (.github/workflows/ci.yml).
        assert!(
            std::env::var_os("KITION_REQUIRE_KITS").is_none_or(|value| value != "1"),
            "kit.{name}: no executable with a kit.json beside it (KITION_REQUIRE_KITS=1)"
        );
        eprintln!("skipped: build kition-{name} (cargo build -p kition-{name} in its repository)");
    }
    found
}

/// Whether a call's structured content is what the tool's `outputSchema` in `tools/list` says
/// (KHP A1, A18), a failure's included.
fn conforms(listed: &Value, name: &str, result: &Value) {
    let schema = listed["result"]["tools"]
        .as_array()
        .and_then(|tools| tools.iter().find(|tool| tool["name"] == name))
        .map(|tool| tool["outputSchema"].clone())
        .unwrap_or_default();
    assert_eq!(schema["type"], "object", "{name} lists an output schema");
    let validator = jsonschema::validator_for(&schema).unwrap_or_else(|err| panic!("{err}"));
    let content = &result["structuredContent"];
    let errors: Vec<String> = validator
        .iter_errors(content)
        .map(|error| error.to_string())
        .collect();
    assert!(
        errors.is_empty(),
        "{name}'s result does not match its output schema: {errors:?}\n{content}"
    );
}

#[tokio::test]
async fn calls_a_real_kit_and_returns_its_preview() {
    let Some((binary, kit)) = real_kit("design") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::create_dir_all(dir.path().join("art")).unwrap_or_else(|err| panic!("{err}"));
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../kition-kits/tests/fixtures/Poster.kdesign"),
        dir.path().join("art/Poster.kdesign"),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    // `design_batch` is offered only by a kit that declares `agent.batch` (the SDK's tool contract).
    let batch = kit.agent.batch;
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(binary))]);
    let app = app(kits.clone());
    let (_, listed) = post(
        &app,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool["name"].as_str())
                .collect()
        })
        .unwrap_or_default();
    let expected: Vec<&str> = [
        "design_inspect",
        "design_commands",
        "design_run",
        "design_draft_ready",
        "design_draft_reopen",
        "design_query",
        "design_batch",
        "design_check",
        "design_export",
        "design_create",
    ]
    .into_iter()
    .filter(|name| batch || *name != "design_batch")
    .collect();
    assert_eq!(names, expected);
    let read_only = |name: &str| {
        listed["result"]["tools"]
            .as_array()
            .and_then(|tools| tools.iter().find(|tool| tool["name"] == name))
            .map(|tool| tool["annotations"]["readOnlyHint"].clone())
            .unwrap_or_default()
    };
    assert_eq!(
        read_only("design_check"),
        true,
        "design_check changes nothing"
    );
    if batch {
        assert_eq!(read_only("design_batch"), false, "design_batch writes");
    }
    assert_eq!(
        listed["result"]["tools"][0]["annotations"]["readOnlyHint"],
        true
    );
    assert_eq!(
        listed["result"]["tools"][2]["annotations"]["readOnlyHint"],
        false
    );

    let (_, inspected) = post(&app, json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "design_inspect", "arguments": { "path": "art/Poster.kdesign", "preview": true } } })).await;
    let result = &inspected["result"];
    assert_eq!(result["isError"], false, "{result}");
    conforms(&listed, "design_inspect", result);
    assert_eq!(result["structuredContent"]["path"], "art/Poster.kdesign");
    let image = result["content"]
        .as_array()
        .and_then(|content| content.iter().find(|block| block["type"] == "image"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(image["mimeType"], "image/png");

    let (_, refused) = post(&app, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "design_inspect", "arguments": { "path": "../outside.kdesign" } } })).await;
    assert_eq!(refused["result"]["isError"], true);
    conforms(&listed, "design_inspect", &refused["result"]);
    assert!(
        refused["result"]["structuredContent"]["error"]["code"].is_string(),
        "{refused}"
    );

    // The object model of the real kit: read, or a clear `unsupported` when its build serves none.
    let (_, queried) = post(&app, json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "design_query", "arguments": { "path": "art/Poster.kdesign", "describe": "types", "objects": ["root"] } } })).await;
    let result = &queried["result"];
    conforms(&listed, "design_query", result);
    if result["isError"] == true {
        assert_eq!(
            result["structuredContent"]["error"]["code"], "unsupported",
            "{result}"
        );
    } else {
        assert!(
            result["structuredContent"]["objects"][0]["id"].is_string(),
            "{result}"
        );
        assert!(result["structuredContent"]["types"].is_string(), "{result}");
    }
    // Diagnostics of the real kit, or a clear `unsupported` when its build predates `file.check`.
    let (_, checked) = post(&app, json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "design_check", "arguments": { "path": "art/Poster.kdesign" } } })).await;
    let result = &checked["result"];
    conforms(&listed, "design_check", result);
    if result["isError"] == true {
        assert_eq!(
            result["structuredContent"]["error"]["code"], "unsupported",
            "{result}"
        );
    } else {
        assert!(
            result["structuredContent"]["diagnostics"].is_array(),
            "{result}"
        );
    }
    kits.shutdown().await;
}

/// A design of the earlier editor and the library it links, as that editor saved them: Kition makes
/// their Mockup copies, and the real Mockup opens the document, reads the library through its copy's
/// name, changes it and saves it (another Mockup reads the change from the disk), and the design still
/// knows its copy. The two files were made with
/// the editor's engine before its name changed (Kition 0.2.2026122801).
/// Case: regressions/issue-earlier-design-keeps-its-file.
#[tokio::test]
async fn an_earlier_design_and_its_library_open_in_mockup() {
    let Some((binary, kit)) = real_kit("mockup") else {
        return;
    };
    let earlier = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../kition-workspace/tests/fixtures/earlier");
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap_or_else(|err| panic!("{err}"));
    let copied = |name: &str| {
        kition_workspace::earlier_design::to_mockup(&work.join(name), Some(dir.path()))
            .unwrap_or_else(|err| panic!("{name}: {err}"))
            .unwrap_or_else(|| panic!("{name} is an earlier design"))
    };
    for name in ["Design System.kdesign", "App.kdesign"] {
        std::fs::copy(earlier.join(name), work.join(name)).unwrap_or_else(|err| panic!("{err}"));
        assert!(copied(name).made);
    }

    let path = "work/App.kmockup";
    let kits = KitManager::new(
        Some(dir.path().to_path_buf()),
        vec![(kit, Some(binary.clone()))],
    );
    let opened = kits
        .open(Caller::User, path)
        .await
        .unwrap_or_else(|err| panic!("open: {err}"));
    let run = async |command: &str, params: Value| {
        let params = params.as_object().cloned().unwrap_or_default();
        kits.execute(
            Caller::User,
            "kit.mockup",
            &opened.document_id,
            command,
            params,
        )
        .await
        .unwrap_or_else(|err| panic!("{command}: {err}"))
        .result
        .unwrap_or_default()
    };
    let listed = run("library.list", json!({})).await;
    let library = &listed["libraries"][0];
    assert_eq!(library["path"], "Design System.kmockup", "{listed}");
    assert_eq!(library["version"], 1, "{listed}");
    assert!(library.get("error").is_none(), "the copy is read: {listed}");
    kits.shutdown().await;

    let edit = json!({ "path": path, "steps": [{ "command": "node.add", "params": {
        "kind": "rectangle", "parent": "page:1", "frame": { "x": 10, "y": 10, "width": 40, "height": 40 },
    } }] });
    let edited = kition_kits::tools::call(&kits, "mockup_run", &edit).await;
    let Some(Ok(edited)) = edited else {
        panic!("{edited:?}");
    };
    kits.shutdown().await;

    // The change is in the file: an editor that never saw it made has the rectangle where it was put.
    let id = &edited.output["completed"][0]["result"]["id"];
    assert!(id.is_string(), "{}", edited.output);
    let kits = KitManager::new(Some(dir.path().to_path_buf()), vec![(kit, Some(binary))]);
    let opened = kits
        .open(Caller::User, path)
        .await
        .unwrap_or_else(|err| panic!("open again: {err}"));
    let params = json!({ "id": id }).as_object().cloned().unwrap_or_default();
    let read = kits
        .execute(
            Caller::User,
            "kit.mockup",
            &opened.document_id,
            "node.get",
            params,
        )
        .await
        .unwrap_or_else(|err| panic!("node.get: {err}"))
        .result
        .unwrap_or_default();
    assert_eq!(read["kind"], "rectangle", "{read}");
    let frame = ["x", "y", "width", "height"].map(|field| read[field].as_f64());
    assert_eq!(
        frame,
        [Some(10.0), Some(10.0), Some(40.0), Some(40.0)],
        "{read}"
    );
    kits.shutdown().await;
    let again = copied("App.kdesign");
    assert_eq!(
        (again.path, again.made),
        (work.join("App.kmockup"), false),
        "Mockup keeps what the copy says of its origin"
    );
    for name in ["Design System.kdesign", "App.kdesign"] {
        assert_eq!(
            std::fs::read(work.join(name)).ok(),
            std::fs::read(earlier.join(name)).ok(),
            "{name}"
        );
    }
}
