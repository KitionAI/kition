//! A terminal agent's kit writes reach its session's log. The agent reaches the kit tools at
//! the session's own route (`POST /agent/sessions/{id}/mcp/kits`); each write it completes is
//! logged as `tool/call` and `tool/result` with the kit's receipt, in a turn opened at the first
//! write, so the window builds the session's changes card from the log as it does a chat turn's.
//! Reads and failed calls are not logged, and a chat session has no such route.
//!
//! Case: `kition.agent.local-agents/terminal-kit-writes`.
//!
//! The mock kit executable is built with the workspace (`cargo build -p kition-kit-mock`); when
//! it is missing locally, the test says so and passes.
#![cfg(unix)]

use axum::Router;
use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use kition_agent::{Agent, AgentConfig, AgentState, router};
use kition_ai::engine::Engine;
use kition_http::AuthConfig;
use kition_kits::{KitDefinition, KitManager};
use kition_store::Db;
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

/// The mock kit executable, built with the workspace, from any Cargo test executable layout;
/// required on CI.
fn mock_kit() -> Option<std::path::PathBuf> {
    let path = std::env::current_exe().ok().and_then(|exe| {
        let name = format!("kition-kit-mock{}", std::env::consts::EXE_SUFFIX);
        exe.parent()?
            .ancestors()
            .map(|dir| dir.join(&name))
            .find(|path| path.is_file())
    });
    assert!(
        path.is_some() || std::env::var_os("CI").is_none(),
        "build kition-kit-mock first (cargo build -p kition-kit-mock)"
    );
    path
}

/// A kit `kit.termwrite` editing `.termwrite` files, played by the mock.
fn kit() -> &'static KitDefinition {
    static KIT: std::sync::OnceLock<&'static KitDefinition> = std::sync::OnceLock::new();
    KIT.get_or_init(|| {
        let manifest = json!({
            "khp": "1.0", "id": "kit.termwrite", "name": "Kition termwrite", "version": "0.0.0",
            "formats": [{ "id": "termwrite", "extensions": ["termwrite"], "role": "edit" }],
            "creates": [{ "id": "mock.text", "extension": "termwrite" }],
            "agent": { "prefix": "termwrite", "tools": "document" },
            "headless": { "executable": "kition-kit-mock", "protocol": "kition-kit/1" }
        });
        KitDefinition::from_manifest(&manifest).unwrap_or_else(|error| panic!("{error}"))
    })
}

async fn call(app: &Router, method: &str, uri: &str, body: Value) -> (u16, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap_or_else(|err| panic!("{err}"));
    let response = app
        .clone()
        .oneshot(request)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let status = response.status().as_u16();
    let bytes = response
        .into_body()
        .collect()
        .await
        .map(|body| body.to_bytes().to_vec())
        .unwrap_or_default();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

async fn new_session(app: &Router, agent: &str) -> i64 {
    let (status, body) = call(app, "POST", "/agent/sessions", json!({ "agent": agent })).await;
    assert_eq!(status, 200, "{body}");
    body["data"]["id"].as_i64().unwrap_or_default()
}

/// The session's log, each event checked against `agent-session-events.schema.json`.
async fn session_events(app: &Router, session_id: i64) -> Vec<Value> {
    let uri = format!("/agent/sessions/{session_id}/session-events");
    let (status, body) = call(app, "GET", &uri, json!({})).await;
    assert_eq!(status, 200, "{body}");
    let mut schema: Value = serde_json::from_str(include_str!(
        "../../../contracts/runtime/agent-session-events.schema.json"
    ))
    .unwrap_or_else(|err| panic!("{err}"));
    schema["$ref"] = json!("#/$defs/sessionEvent");
    let validator = jsonschema::validator_for(&schema).unwrap_or_else(|err| panic!("{err}"));
    let items = body["data"]["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for item in &items {
        let errors: Vec<String> = validator
            .iter_errors(item)
            .map(|error| error.to_string())
            .collect();
        assert!(errors.is_empty(), "{}\n{item}", errors.join("; "));
    }
    items
}

fn tool_call(id: i64, name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
}

/// The runtime's routes with the mock kit, over a workspace holding `Notes.termwrite` ("hello"); `None`
/// when the mock is not built locally.
struct Fixture {
    app: Router,
    workspace: tempfile::TempDir,
    _bin: tempfile::TempDir,
    _uploads: tempfile::TempDir,
}

fn fixture() -> Option<Fixture> {
    use std::os::unix::fs::PermissionsExt;
    let Some(mock) = mock_kit() else {
        eprintln!("skipped: build kition-kit-mock first (cargo build -p kition-kit-mock)");
        return None;
    };
    let bin = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let launcher = bin.path().join("kition-termwrite-mock.sh");
    std::fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nKITION_KIT_MOCK_AS=kit.termwrite:termwrite exec '{}' \"$@\"\n",
            mock.display()
        ),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|err| panic!("{err}"));
    let workspace = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let uploads = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(workspace.path().join("Notes.termwrite"), "hello")
        .unwrap_or_else(|err| panic!("{err}"));
    let db = Db::open_in_memory().unwrap_or_else(|err| panic!("{err}"));
    let agent = Agent::new(AgentConfig {
        db: db.clone(),
        engine: Engine::new(uploads.path().to_path_buf(), None),
        workspace_dir: workspace.path().to_path_buf(),
        upload_dir: uploads.path().to_path_buf(),
        policy_path: None,
        hooks: None,
        mcp_path: None,
        kits: Some(KitManager::new(
            Some(workspace.path().to_path_buf()),
            vec![(kit(), Some(launcher))],
        )),
        kition_mcp: None,
        agent_dir: None,
    });
    let app = router(AgentState {
        auth: AuthConfig { db },
        agent,
        ai_gate: Arc::new(|| true),
        workspace_id: "0123456789abcdef".into(),
    });
    Some(Fixture {
        app,
        workspace,
        _bin: bin,
        _uploads: uploads,
    })
}

fn types(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| event["type"].as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_kit_writes_are_logged_with_their_receipts() {
    let Some(Fixture {
        app,
        workspace,
        _bin,
        _uploads,
    }) = fixture()
    else {
        return;
    };

    let session = new_session(&app, "claude").await;
    let kits = format!("/agent/sessions/{session}/mcp/kits");
    assert!(
        session_events(&app, session).await.is_empty(),
        "a terminal session starts with an empty log"
    );

    // A read changes nothing and is not logged.
    let (status, answer) = call(
        &app,
        "POST",
        &kits,
        tool_call(1, "termwrite_inspect", json!({ "path": "Notes.termwrite" })),
    )
    .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    assert!(session_events(&app, session).await.is_empty());

    // A write the agent completes is logged with the kit's receipt, in a turn.
    let arguments = json!({ "path": "Notes.termwrite", "steps": [{ "command": "text.append", "params": { "text": " world" } }] });
    let (status, answer) = call(
        &app,
        "POST",
        &kits,
        tool_call(2, "termwrite_run", arguments.clone()),
    )
    .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    let events = session_events(&app, session).await;
    assert_eq!(
        types(&events),
        ["turn/start", "step/start", "tool/call", "tool/result"],
        "{events:?}"
    );
    assert_eq!(events[0]["turn"], 1);
    assert_eq!(events[2]["name"], "termwrite_run");
    assert_eq!(events[2]["arguments"], arguments);
    let result = &events[3];
    assert_eq!(result["callId"], events[2]["callId"]);
    assert_eq!(result["isError"], false);
    assert_eq!(result["value"]["name"], "termwrite_run");
    assert_eq!(
        result["value"]["output"], answer["result"]["structuredContent"],
        "the receipt the agent was answered"
    );
    assert!(
        result["value"]["summary"]
            .as_str()
            .is_some_and(|summary| !summary.is_empty() && !summary.contains('{')),
        "{result}"
    );

    // A second write joins the same turn; a refused one is logged as failed, with the kit's error.
    let (_, answer) = call(
        &app,
        "POST",
        &kits,
        tool_call(
            3,
            "termwrite_run",
            json!({ "path": "Notes.termwrite", "steps": [{ "command": "text.append", "params": { "text": "!" } }] }),
        ),
    )
    .await;
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    let (_, answer) = call(
        &app,
        "POST",
        &kits,
        tool_call(
            4,
            "termwrite_run",
            json!({ "path": "Missing.termwrite", "steps": [{ "command": "text.append", "params": { "text": "!" } }] }),
        ),
    )
    .await;
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    let events = session_events(&app, session).await;
    assert_eq!(
        types(&events),
        [
            "turn/start",
            "step/start",
            "tool/call",
            "tool/result",
            "tool/call",
            "tool/result",
            "tool/call",
            "tool/result"
        ],
        "{events:?}"
    );
    assert_eq!(events[7]["isError"], true, "{events:?}");
    assert_eq!(events[7]["callId"], events[6]["callId"]);
    assert!(
        events
            .iter()
            .filter(|event| event["type"] == "tool/call")
            .all(|event| event["turn"] == 1)
    );
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("Notes.termwrite")).unwrap_or_default(),
        "hello world!",
    );

    // A chat session's agent reports its own tool calls: it has no such route.
    let chat = new_session(&app, "kition").await;
    let (status, _) = call(
        &app,
        "POST",
        &format!("/agent/sessions/{chat}/mcp/kits"),
        tool_call(5, "termwrite_inspect", json!({ "path": "Notes.termwrite" })),
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = call(
        &app,
        "POST",
        "/agent/sessions/999/mcp/kits",
        tool_call(6, "termwrite_inspect", json!({ "path": "Notes.termwrite" })),
    )
    .await;
    assert_eq!(status, 404);
}

/// Two terminal sessions are two agents to the kits: one cannot undo the other's edit.
#[tokio::test(flavor = "multi_thread")]
async fn terminal_kit_writes_one_session_cannot_undo_another_sessions_edit() {
    let Some(Fixture {
        app,
        workspace,
        _bin,
        _uploads,
    }) = fixture()
    else {
        return;
    };
    let first = format!(
        "/agent/sessions/{}/mcp/kits",
        new_session(&app, "claude").await
    );
    let second = format!(
        "/agent/sessions/{}/mcp/kits",
        new_session(&app, "claude").await
    );
    let append = |id: i64, text: &str| {
        tool_call(
            id,
            "termwrite_run",
            json!({ "path": "Notes.termwrite", "steps": [{ "command": "text.append", "params": { "text": text } }] }),
        )
    };
    let (_, answer) = call(&app, "POST", &first, append(1, " world")).await;
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    let (_, answer) = call(&app, "POST", &second, append(2, "!")).await;
    assert_eq!(answer["result"]["isError"], false, "{answer}");

    let undo = tool_call(
        3,
        "termwrite_run",
        json!({ "path": "Notes.termwrite", "steps": [{ "command": "edit.undo" }] }),
    );
    let (_, answer) = call(&app, "POST", &first, undo).await;
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    assert!(
        answer.to_string().contains("another agent's edit"),
        "{answer}"
    );
    assert_eq!(
        std::fs::read_to_string(workspace.path().join("Notes.termwrite")).unwrap_or_default(),
        "hello world!",
    );
}
