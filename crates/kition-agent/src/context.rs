//! What an agent on this computer cannot see or do by itself in Kition, as
//! the session's own MCP server (`POST .../mcp`, with the session's scoped
//! token, `contracts/runtime/agent-terminal.schema.json`):
//! - `open_document`: the document open in Kition beside a terminal; the
//!   window reports it (`POST .../terminal/document`).
//! - `show_document` and `new_document`: open a workspace file in Kition for
//!   the person to see, or make a new empty one and open it. The window hears
//!   it on the runtime bridge (`workspace/openDocument`), and the tool answers
//!   once the file's editor is live.
//!
//! Claude Code says here which conversation it is in when the person changes
//! it (`terminal::NOTE_CONVERSATION`), a call of its hook and of no model.
//!
//! A kit's tools work only on a file open in its editor when the app has no
//! headless kit. For a call on another file the window opens one the person
//! does not see (`unseen_opener`), so an agent that reads a file changes
//! nothing in the person's window. What an agent changes the window then shows
//! in a tab, but never a file the person had closed: `show_document` says so,
//! and shows it only when the person asked (`asked`).

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use kition_core::{AppError, AppResult};
use kition_http::{CurrentUser, JsonBody, ok};
use kition_kits::OpenUnseen;
use kition_kits::bridge::{Bridge, LiveDocument};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

use crate::external::terminal::NOTE_CONVERSATION;
use crate::routes::AgentState;
use crate::run::Agent;
use crate::session::owned_session;
use crate::store::AgentSession;

const TOOL: &str = "open_document";
/// The tool that opens an existing workspace file in its kit editor; the kit tools' refusal of a
/// closed file names it (`KitManager::with_opener`).
pub const SHOW: &str = "show_document";
const NEW: &str = "new_document";
/// Asks a window to open a workspace file in its kit's editor, on the runtime bridge.
const OPEN: &str = "workspace/openDocument";
/// How long a tool waits for the window to open a file in its kit editor.
const OPEN_WAIT: Duration = Duration::from_secs(20);

const INSTRUCTIONS: &str = "Kition is the desktop app you work in. The person reads and edits \
     documents there; call open_document to learn which one is open now whenever they say \
     \"this document\", \"the current file\", \"this slide\", \"this ppt\" or similar, \
     instead of searching the folder. The kition server's tools read and edit any document of the \
     workspace, open or not. To make a new document, call new_document; to put a document in front \
     of the person, call show_document, and only for that.";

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
    Ok(match answer(&state.agent, &session, &message).await {
        Some(answer) => (
            [(header::CONTENT_TYPE, "application/json")],
            answer.to_string(),
        )
            .into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    })
}

/// The answer to one message; `None` for a notification.
async fn answer(agent: &Agent, session: &AgentSession, message: &Value) -> Option<Value> {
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
                TOOL => open_document(agent, session.id),
                SHOW => show_document(agent, &arguments).await,
                NEW => new_document(agent, &arguments).await,
                NOTE_CONVERSATION => {
                    let said = serde_json::from_value(arguments).unwrap_or_default();
                    match crate::terminals::note_conversation(agent, session, &said).await {
                        // Claude Code shows nothing of an empty answer.
                        Ok(()) => json!({ "content": [], "isError": false }),
                        Err(why) => text_result(why.to_string(), Value::Null, true),
                    }
                }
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
            "description": SHOW_DESCRIPTION,
            "inputSchema": show_schema(),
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

/// What [`SHOW`] does, for this server and for Kition Agent's tool of that name.
pub(crate) const SHOW_DESCRIPTION: &str = "Shows a workspace file to the person, in a tab of Kition, and \
     answers once it is open. Call it only for a document the person should see, such as one they \
     ask you to open. To read or edit a document you do not need it: the kit tools work on a file \
     that is not open too, and Kition shows what you change.";

/// The arguments of [`SHOW`].
pub(crate) fn show_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "The file's path in the workspace folder." },
            "asked": { "type": "boolean", "description": "The person asks to see this file now. A file they closed is shown again only with it." },
        },
        "required": ["path"],
        "additionalProperties": false,
    })
}

/// Asks the windows to `method` the file `params.path` and waits until one has it open as `ready`
/// wants it; at once when one does already.
async fn open_as(
    bridge: &Bridge,
    method: &str,
    params: Value,
    ready: impl Fn(&LiveDocument) -> bool,
) -> Option<LiveDocument> {
    let path = argument(&params, "path").to_owned();
    if let Some(document) = bridge.find(&path).await.filter(&ready) {
        return Some(document);
    }
    // Nobody is there to open it.
    if !bridge.connected() {
        return None;
    }
    bridge.broadcast(method, params);
    let deadline = tokio::time::Instant::now() + OPEN_WAIT;
    loop {
        if let Some(document) = bridge.find(&path).await.filter(&ready) {
            return Some(document);
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Has a window open the file of a kit tool's call that no editor has open, out of the person's
/// sight (`KitManager::with_unseen_opener`); the window closes it once it is no longer used.
pub fn unseen_opener(bridge: Arc<Bridge>) -> OpenUnseen {
    Arc::new(move |path| {
        let bridge = bridge.clone();
        Box::pin(async move {
            let params = json!({ "path": path, "unseen": true });
            open_as(&bridge, OPEN, params, |_| true).await.is_some()
        })
    })
}

/// Asks the window to `method` the file of `params` ([`OPEN`], or `workspace/newDocument`: make it
/// with its kit's engine, then open it) and waits until the person can see it in its kit editor.
/// A file the person closed is not shown again unless they asked, and the answer says so.
async fn ask_window(agent: &Agent, method: &str, params: Value) -> Value {
    let path = argument(&params, "path").to_owned();
    let asked = params["asked"] == true;
    let Some(kits) = agent.kits() else {
        return text_result(
            format!("Kition cannot open `{path}` here."),
            json!({ "open": false, "path": path }),
            true,
        );
    };
    let ready = |document: &LiveDocument| document.shown || (document.closed_by_person && !asked);
    let Some(document) = open_as(kits.bridge(), method, params, ready).await else {
        return text_result(
            format!(
                "Asked Kition to open `{path}`, but its editor did not open it in time. Ask the person to open `{path}` in Kition, then go on."
            ),
            json!({ "open": false, "path": path }),
            true,
        );
    };
    if !document.shown {
        return text_result(
            format!(
                "The person closed `{path}`, so Kition does not show it again. You can still read and edit it with the kition server's tools. If the person asks to see it now, call show_document with `asked: true`."
            ),
            json!({ "open": true, "path": path, "shown": false, "closedByPerson": true }),
            false,
        );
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
        Ok((relative, _)) => {
            let refused = agent.kits().and_then(|kits| kits.refused_file(&relative));
            if let Some(why) = refused {
                return text_result(
                    format!("`{relative}`: {why}."),
                    json!({ "open": false, "path": relative }),
                    true,
                );
            }
            let mut params = json!({ "path": relative });
            if arguments["asked"] == true {
                params["asked"] = json!(true);
            }
            ask_window(agent, OPEN, params).await
        }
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
            let answer = ask_window(agent, "workspace/newDocument", json!({ "path": path })).await;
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
