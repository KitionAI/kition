//! What an agent on this computer cannot see or do by itself in Kition, as
//! the session's own MCP server (`POST .../mcp`, with the session's scoped
//! token, `contracts/runtime/agent-terminal.schema.json`):
//! - `open_document`: the document open in Kition beside a terminal; the
//!   window reports it (`POST .../terminal/document`).
//! - `show_document` and `new_document`: open a workspace file in Kition, or
//!   make a new empty one and open it. A kit's tools work only on a file open
//!   in its editor when the app has no headless kit, so an agent that makes a
//!   document needs Kition to open it. The window hears it on the runtime
//!   bridge (`workspace/openDocument`), and the tool answers once the file's
//!   editor is live.

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use kition_core::{AppError, AppResult};
use kition_http::{CurrentUser, JsonBody, ok};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

use crate::routes::AgentState;
use crate::run::Agent;
use crate::session::owned_session;

const TOOL: &str = "open_document";
/// The tool that opens an existing workspace file in its kit editor; the kit tools' refusal of a
/// closed file names it (`KitManager::with_opener`).
pub const SHOW: &str = "show_document";
const NEW: &str = "new_document";
/// How long a tool waits for the window to open a file in its kit editor.
const OPEN_WAIT: Duration = Duration::from_secs(20);

const INSTRUCTIONS: &str = "Kition is the desktop app you work in. The person reads and edits \
     documents there; call open_document to learn which one is open now whenever they say \
     \"this document\", \"the current file\", \"this slide\", \"this ppt\" or similar, \
     instead of searching the folder. To make a new document, call new_document; to work on a \
     workspace file that is not open, call show_document: Kition opens it, and the kition \
     server's tools then work on it.";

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
    Ok(match answer(&state.agent, session.id, &message).await {
        Some(answer) => (
            [(header::CONTENT_TYPE, "application/json")],
            answer.to_string(),
        )
            .into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    })
}

/// The answer to one message; `None` for a notification.
async fn answer(agent: &Agent, session_id: i64, message: &Value) -> Option<Value> {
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
        "tools/list" => json!({ "tools": tools(agent) }),
        "tools/call" => {
            let name = message
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let arguments = message
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match name {
                TOOL => open_document(agent, session_id),
                SHOW => show_document(agent, &arguments).await,
                NEW => new_document(agent, &arguments).await,
                _ => return Some(error(id, -32602, &format!("Unknown tool: {name}"))),
            }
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

/// The extensions `new_document` makes, from the kits' `creates`.
fn new_extensions(agent: &Agent) -> Vec<String> {
    let mut extensions: Vec<String> = agent
        .kits()
        .map(|kits| {
            kits.definitions()
                .flat_map(|kit| {
                    kit.creates
                        .iter()
                        .map(|(extension, _)| (*extension).to_owned())
                })
                .collect()
        })
        .unwrap_or_default();
    extensions.sort();
    extensions.dedup();
    extensions
}

/// The tools: `open_document` always; `show_document` and `new_document`
/// when the runtime has kit editors to open files in.
fn tools(agent: &Agent) -> Vec<Value> {
    let mut tools = vec![tool()];
    if agent.kits().is_some_and(|kits| kits.editors()) {
        tools.push(json!({
            "name": SHOW,
            "title": "Show document",
            "description": "Opens a workspace file in Kition, in its kit's editor, and answers \
                once it is open. The kition server's tools work only on a file open in Kition, \
                so call this before them on a file that is not open (one you exported or \
                copied, or one the person names).",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string", "description": "The file's path in the workspace folder." } },
                "required": ["path"],
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false },
        }));
        tools.push(json!({
            "name": NEW,
            "title": "New document",
            "description": "Makes a new, empty document in the workspace and opens it in Kition, \
                in its kit's editor; answers its path once it is open. Then fill it with the \
                kition server's tools (`<kit>_commands`, `<kit>_run`). Never make a document's \
                file yourself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "extension": { "type": "string", "enum": new_extensions(agent), "description": "The kind of document, by its extension." },
                    "name": { "type": "string", "description": "Its name, without the extension." },
                    "folder": { "type": "string", "description": "The workspace folder to put it in; empty for the top." },
                },
                "required": ["extension", "name"],
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false },
        }));
    }
    tools
}

fn text_result(text: String, structured: Value, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": structured, "isError": is_error })
}

fn argument<'a>(arguments: &'a Value, key: &str) -> &'a str {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
}

/// Asks the window to open `path` and waits until its kit editor has it.
async fn open_in_window(agent: &Agent, path: &str) -> Value {
    ask_window(agent, path, "workspace/openDocument").await
}

/// Asks the window to `method` the file `path` (`workspace/openDocument`, or
/// `workspace/newDocument`: make it with its kit's engine, then open it) and waits until its kit
/// editor has it.
async fn ask_window(agent: &Agent, path: &str, method: &str) -> Value {
    let Some(kits) = agent.kits() else {
        return text_result(
            format!("Kition cannot open `{path}` here."),
            json!({ "open": false, "path": path }),
            true,
        );
    };
    let bridge = kits.bridge();
    if bridge.find(path).await.is_none() {
        bridge.broadcast(method, json!({ "path": path }));
        let deadline = tokio::time::Instant::now() + OPEN_WAIT;
        while bridge.find(path).await.is_none() {
            if tokio::time::Instant::now() >= deadline {
                return text_result(
                    format!(
                        "Asked Kition to open `{path}`, but its editor did not open it in time. Ask the person to open `{path}` in Kition, then go on."
                    ),
                    json!({ "open": false, "path": path }),
                    true,
                );
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    text_result(
        format!("`{path}` is open in Kition; the kition server's tools work on it now."),
        json!({ "open": true, "path": path }),
        false,
    )
}

/// `show_document`, for this server and for Kition Agent's tool of that name (`tools/kits.rs`).
pub(crate) async fn show_document(agent: &Agent, arguments: &Value) -> Value {
    let path = argument(arguments, "path");
    match agent.workspace().locate_existing(path) {
        Ok((relative, _)) => open_in_window(agent, &relative).await,
        Err(message) => text_result(
            format!("`{path}`: {message}"),
            json!({ "open": false }),
            true,
        ),
    }
}

async fn new_document(agent: &Agent, arguments: &Value) -> Value {
    let extension = argument(arguments, "extension")
        .trim_start_matches('.')
        .to_ascii_lowercase();
    let known = new_extensions(agent);
    if !known.contains(&extension) {
        return text_result(
            format!(
                "Kition makes no new `.{extension}` document; it makes {}.",
                known
                    .iter()
                    .map(|ext| format!(".{ext}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            json!({ "open": false }),
            true,
        );
    }
    let name = argument(arguments, "name");
    let name = if name.is_empty() { "Untitled" } else { name };
    // The name is picked here and the window makes the file: the kit's own new document, made
    // by the kit's engine as Kition's New menu makes one, then opens it. Nothing is written here
    // first: the window's write makes a new file only and refuses to replace one (an empty
    // placeholder too), and a kit's editor opens no empty file.
    match agent.workspace().free_name(
        argument(arguments, "folder"),
        &format!("{name}.{extension}"),
    ) {
        Ok(name) => {
            let path = &*name;
            let answer = ask_window(agent, path, "workspace/newDocument").await;
            if answer["isError"] == true && !agent.workspace().root().join(path).exists() {
                return text_result(
                    format!(
                        "Kition could not make `{path}`: its window did not make the document. Ask the person to make it with Kition's New menu, then call show_document."
                    ),
                    json!({ "open": false, "path": path }),
                    true,
                );
            }
            answer
        }
        Err(message) => text_result(
            format!("Could not make the document: {message}"),
            json!({ "open": false }),
            true,
        ),
    }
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
