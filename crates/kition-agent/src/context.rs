//! What a terminal agent cannot see: the document open in Kition beside
//! it. The window reports it (`POST .../terminal/document`) and the agent
//! asks for it through the session's own MCP server
//! (`POST .../mcp`, tool `open_document`), with the session's scoped token
//! (`contracts/runtime/agent-terminal.schema.json`).

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use kition_core::{AppError, AppResult};
use kition_http::{CurrentUser, JsonBody, ok};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::routes::AgentState;
use crate::run::Agent;
use crate::session::owned_session;

const TOOL: &str = "open_document";

const INSTRUCTIONS: &str = "Kition is the desktop app this terminal runs in. The person reads \
     and edits documents there; call open_document to learn which one is open now whenever they \
     say \"this document\", \"the current file\", \"this slide\", \"this ppt\" or similar, \
     instead of searching the folder.";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Document {
    /// The open document's path in the workspace folder; empty when none is open.
    path: String,
}

fn parse_id(raw: &str) -> AppResult<i64> {
    raw.trim()
        .parse()
        .map_err(|_| AppError::bad_request("Invalid session ID"))
}

/// Records the document open beside the session's terminal.
pub async fn set_document(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(document): JsonBody<Document>,
) -> AppResult<Response> {
    let session = owned_session(&state.agent, parse_id(&id)?, user.id).await?;
    state
        .agent
        .external()
        .set_document(session.id, &document.path);
    Ok(ok(json!({ "path": document.path.trim() })))
}

/// The session's MCP server: one JSON-RPC message per request.
pub async fn mcp(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(message): JsonBody<Value>,
) -> AppResult<Response> {
    let session = owned_session(&state.agent, parse_id(&id)?, user.id).await?;
    Ok(match answer(&state.agent, session.id, &message) {
        Some(answer) => (
            [(header::CONTENT_TYPE, "application/json")],
            answer.to_string(),
        )
            .into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    })
}

/// The answer to one message; `None` for a notification.
fn answer(agent: &Agent, session_id: i64, message: &Value) -> Option<Value> {
    let id = message.get("id").filter(|id| !id.is_null())?.clone();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => {
            let version = message
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-06-18");
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "kition-context", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": [tool()] }),
        "tools/call" => {
            let name = message
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            if name != TOOL {
                return Some(error(id, -32602, &format!("Unknown tool: {name}")));
            }
            open_document(agent, session_id)
        }
        _ => return Some(error(id, -32601, &format!("Unknown method: {method}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn tool() -> Value {
    json!({
        "name": TOOL,
        "title": "Open document",
        "description": "The document open in Kition now, the one the person means by \"this \
            document\" or \"the current file\": its path in the workspace folder and on disk. \
            Inspect and edit kit documents (slides, notes, tables, ...) with the kition server's \
            tools, which take the workspace path.",
        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
        "annotations": { "readOnlyHint": true },
    })
}

fn open_document(agent: &Agent, session_id: i64) -> Value {
    let Some(path) = agent.external().document(session_id) else {
        return json!({
            "content": [{ "type": "text", "text": "No document is open in Kition right now." }],
            "structuredContent": { "open": false },
        });
    };
    let absolute = agent.workspace().root().join(&path);
    let absolute = absolute.to_string_lossy();
    json!({
        "content": [{
            "type": "text",
            "text": format!("Open in Kition: {path} (workspace path), at {absolute} on disk."),
        }],
        "structuredContent": { "open": true, "path": path, "absolutePath": absolute },
    })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
