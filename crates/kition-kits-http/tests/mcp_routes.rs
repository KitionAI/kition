//! `POST /mcp/kits`: Kition's kit tools as an MCP server over Streamable HTTP, as DeepSeek
//! Harness's `dsh-mcp-client` and other MCP clients reach a running Kition.

use std::path::PathBuf;

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use kition_http::AuthConfig;
use kition_kits::{KitDefinition, KitManager};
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

/// The Design kit's executable, when it is built in the sibling kit checkout or named by its
/// environment variable.
fn design_binary() -> Option<PathBuf> {
    if let Some(path) =
        std::env::var_os("KITION_KIT_DESIGN_BINARY").filter(|value| !value.is_empty())
    {
        return Some(PathBuf::from(path));
    }
    let sibling = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../../kition-design/target/debug/kition-design{}",
        std::env::consts::EXE_SUFFIX
    ));
    sibling.is_file().then_some(sibling)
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
    let Some((binary, kit)) = design_binary().and_then(|binary| {
        let manifest = kition_kits::definitions::manifest_beside(&binary)?;
        Some((binary, KitDefinition::from_manifest_text(&manifest).ok()?))
    }) else {
        // CI fetches the pinned kits and sets KITION_REQUIRE_KITS=1 (.github/workflows/ci.yml).
        assert!(
            std::env::var_os("KITION_REQUIRE_KITS").is_none_or(|value| value != "1"),
            "kit.design: no executable with a kit.json beside it (KITION_REQUIRE_KITS=1)"
        );
        eprintln!("skipped: build kition-design (cargo build -p kition-design in its repository)");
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
