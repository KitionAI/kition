//! Codex through its App Server (`codex app-server`, JSON-RPC over stdio):
//! one thread per Kition session, one Codex turn per Kition turn. Items
//! (agent messages, commands, file changes, MCP calls, web searches) and
//! approval requests are written by `TurnWriter`, like an ACP agent's.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kition_harness::events::{ContentBlock, QueuedMessage, TodoItem, TodoStatus, TurnEndReason};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::cannot_reopen;
use super::guide::{self, KitFiles};
use super::rpc::{Connection, Incoming, RpcError};
use super::turn::{ToolState, TurnIo, TurnWriter, standard_options};

/// How long a stopped turn waits for Codex to report it interrupted.
const CANCEL_WAIT: Duration = Duration::from_secs(15);
const METHOD_NOT_FOUND: i64 = -32601;
/// The most command output kept in the log per call.
const MAX_OUTPUT: usize = 4000;

/// A live `codex app-server` with one thread open.
pub struct CodexSession {
    conn: Arc<Connection>,
    incoming: tokio::sync::Mutex<mpsc::UnboundedReceiver<Incoming>>,
    /// The thread id, saved on the Kition session to resume it.
    pub id: String,
    /// Set once Codex has a message of the conversation: it keeps no thread before that.
    pub(super) begun: AtomicBool,
    pub model: String,
    /// What Kition tells Codex each turn (`guide::instructions`).
    instructions: String,
    /// The kits whose files Codex may change only through Kition's tools.
    kits: Vec<KitFiles>,
}

/// Where and how a thread opens.
pub struct OpenOptions<'a> {
    pub cwd: &'a Path,
    /// Kition's MCP endpoint and token, added to the thread's config.
    pub mcp: Option<(&'a str, &'a str)>,
    /// The session's own MCP server (`context.rs`: open and make documents), with the same token.
    pub context_url: Option<&'a str>,
    /// A thread id from an earlier process, to resume. When Codex cannot,
    /// none is opened: a new one would know nothing of the chat.
    pub resume: Option<&'a str>,
    /// A thread Codex keeps out of the user's history (connection checks).
    pub ephemeral: bool,
    /// The kits whose tools Kition's MCP server offers (`guide::kit_files`).
    pub kits: Vec<KitFiles>,
}

/// Codex's own plugins that make and edit documents, switched off in a Kition
/// thread: Kition's kits are where its documents are made and changed. A
/// plugin Codex does not have is ignored.
const OWN_DOCUMENT_PLUGINS: &[&str] = &[
    "documents@openai-primary-runtime",
    "presentations@openai-primary-runtime",
    "spreadsheets@openai-primary-runtime",
    "pdf@openai-primary-runtime",
    "template-creator@openai-primary-runtime",
];

const SIGN_IN: &str =
    "Sign in to Codex first: run `codex login` in a terminal, then send your message again.";

impl CodexSession {
    pub async fn open(
        conn: Arc<Connection>,
        incoming: mpsc::UnboundedReceiver<Incoming>,
        options: OpenOptions<'_>,
    ) -> Result<Self, String> {
        let codex = |error: RpcError| format!("Codex: {}", error.message);
        conn.request(
            "initialize",
            // `turn/start.additionalContext`, which carries Kition's instructions, is experimental.
            json!({
                "clientInfo": { "name": "kition", "title": "Kition", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": true },
            }),
        )
        .await
        .map_err(codex)?;
        conn.notify("initialized", json!({})).await.map_err(codex)?;
        let account = conn
            .request("account/read", json!({ "refreshToken": false }))
            .await
            .map_err(codex)?;
        if account["account"].is_null() && account["requiresOpenaiAuth"] != false {
            return Err(SIGN_IN.to_owned());
        }
        let cwd = options.cwd.to_string_lossy().into_owned();
        // The workspace holds documents, not code: the folder's AGENTS.md is not for Codex.
        let mut config = json!({
            "project_doc_max_bytes": 0,
            // Codex's own document plugins would make the files themselves.
            "plugins": OWN_DOCUMENT_PLUGINS
                .iter()
                .map(|plugin| ((*plugin).to_owned(), json!({ "enabled": false })))
                .collect::<serde_json::Map<_, _>>(),
        });
        if let Some((url, token)) = options.mcp {
            // Codex otherwise defers MCP tools behind its tool search, and the model
            // never sees `doc_inspect` before it reaches for the shell.
            let server = |url: &str| {
                json!({
                    "url": url,
                    "http_headers": { "Kition-Token": token },
                    "omit_tools_from": ["code_mode", "deferred"],
                })
            };
            config["mcp_servers"] = json!({ "kition": server(url) });
            if let Some(context_url) = options.context_url {
                config["mcp_servers"]["kition-context"] = server(context_url);
            }
        }
        let instructions = guide::instructions(&options.kits, guide::Channel::Chat);
        // Read-only: Codex writes no file itself. Kit documents change through Kition's
        // tools; any other write asks the person (`item/fileChange/requestApproval`).
        let settings = json!({
            "cwd": cwd,
            "config": config,
            "developerInstructions": instructions,
            "approvalPolicy": "on-request",
            "sandbox": "read-only",
            "ephemeral": options.ephemeral,
        });
        let mut incoming = incoming;
        let result = match options.resume {
            Some(id) => {
                let mut params = settings;
                params["threadId"] = json!(id);
                params["excludeTurns"] = json!(true);
                conn.request("thread/resume", params)
                    .await
                    .map_err(|error| cannot_reopen("Codex", &error.message))?
            }
            None => conn
                .request("thread/start", settings)
                .await
                .map_err(codex)?,
        };
        while incoming.try_recv().is_ok() {}
        let id = result["thread"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if id.is_empty() {
            return Err("Codex did not open a thread.".to_owned());
        }
        Ok(Self {
            conn,
            incoming: tokio::sync::Mutex::new(incoming),
            id,
            begun: AtomicBool::new(options.resume.is_some()),
            model: result["model"].as_str().unwrap_or_default().to_owned(),
            instructions,
            kits: options.kits,
        })
    }

    pub fn is_alive(&self) -> bool {
        self.conn.is_alive()
    }

    pub fn close(&self) {
        self.conn.kill();
    }

    /// Kition's instructions as `turn/start.additionalContext`: application
    /// context, in pieces Codex does not cut.
    fn additional_context(&self) -> Value {
        guide::pieces(&self.instructions)
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                (
                    format!("kition_{:02}", index + 1),
                    json!({ "kind": "application", "value": value }),
                )
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    /// The kit files among `paths`, which Codex may change only through Kition's tools.
    fn kit_files_in(&self, paths: &[String]) -> Vec<String> {
        paths
            .iter()
            .filter(|path| guide::is_kit_file(&self.kits, path))
            .cloned()
            .collect()
    }

    /// The turn's input: its text, and its images as data URLs.
    fn input(content: &[ContentBlock]) -> Vec<Value> {
        content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(json!({ "type": "text", "text": text })),
                ContentBlock::Image { url } if url.starts_with("data:") => {
                    Some(json!({ "type": "image", "url": url }))
                }
                ContentBlock::Image { .. } => None,
            })
            .collect()
    }
}

fn truncate(text: &str) -> String {
    if text.chars().count() <= MAX_OUTPUT {
        return text.to_owned();
    }
    let kept: String = text.chars().take(MAX_OUTPUT).collect();
    format!("{kept}\n…")
}

/// The log's view of a tool item, or `None` for items that are not tools.
fn tool_of(item: &Value) -> Option<ToolState> {
    let text = |key: &str| item[key].as_str().unwrap_or_default().to_owned();
    let (name, title, input) = match item["type"].as_str()? {
        "commandExecution" => (
            "agent_execute",
            text("command"),
            json!({ "command": item["command"], "cwd": item["cwd"] }),
        ),
        "fileChange" => {
            let paths: Vec<&str> = item["changes"]
                .as_array()
                .map(|changes| {
                    changes
                        .iter()
                        .filter_map(|change| change["path"].as_str())
                        .collect()
                })
                .unwrap_or_default();
            (
                "agent_edit",
                format!("Edit {}", paths.join(", ")),
                json!({ "paths": paths }),
            )
        }
        "mcpToolCall" => (
            "agent_mcp",
            format!("{} · {}", text("server"), text("tool")),
            item["arguments"].clone(),
        ),
        "webSearch" => (
            "agent_search",
            text("query"),
            json!({ "query": item["query"] }),
        ),
        "imageView" => ("agent_read", text("path"), json!({ "path": item["path"] })),
        _ => return None,
    };
    Some(ToolState {
        name: name.to_owned(),
        title,
        input,
        ..ToolState::default()
    })
}

/// What a finished tool item showed, and whether it failed.
fn settle(state: &mut ToolState, item: &Value) -> bool {
    let status = item["status"].as_str().unwrap_or("completed");
    let mut failed = matches!(status, "failed" | "declined");
    match item["type"].as_str() {
        Some("commandExecution") => {
            let output = item["aggregatedOutput"].as_str().unwrap_or_default();
            state.content = vec![truncate(output)];
            state.output = json!({ "exitCode": item["exitCode"], "output": truncate(output) });
        }
        Some("fileChange") => {
            state.content = item["changes"]
                .as_array()
                .map(|changes| {
                    changes
                        .iter()
                        .filter_map(|change| {
                            change["path"].as_str().map(|path| format!("Edited {path}"))
                        })
                        .collect()
                })
                .unwrap_or_default();
        }
        Some("mcpToolCall") => {
            if let Some(message) = item["error"]["message"].as_str() {
                failed = true;
                state.content = vec![message.to_owned()];
            } else {
                state.content = item["result"]["content"]
                    .as_array()
                    .map(|content| {
                        content
                            .iter()
                            .filter_map(|block| block["text"].as_str().map(truncate))
                            .collect()
                    })
                    .unwrap_or_default();
            }
        }
        _ => {}
    }
    if status == "declined" {
        state.content.push("Declined.".into());
    }
    failed
}

fn plan(params: &Value) -> Vec<TodoItem> {
    params["plan"]
        .as_array()
        .map(|steps| {
            steps
                .iter()
                .map(|step| TodoItem {
                    content: step["step"].as_str().unwrap_or_default().to_owned(),
                    status: match step["status"].as_str() {
                        Some("completed") => TodoStatus::Completed,
                        Some("inProgress") => TodoStatus::InProgress,
                        _ => TodoStatus::Pending,
                    },
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The state of one Codex turn.
struct CodexTurn {
    /// Codex's id of the turn.
    id: String,
    /// Agent messages that streamed deltas, so their completed text is not
    /// written twice.
    streamed: std::collections::HashSet<String>,
    /// Set by `turn/completed`.
    ended: Option<Result<(TurnEndReason, String), String>>,
}

/// Answers an approval request after asking the user.
async fn approval(
    writer: &mut TurnWriter<'_>,
    session: &CodexSession,
    id: Value,
    method: &str,
    params: &Value,
) {
    let call_id = params["itemId"].as_str().unwrap_or_default().to_owned();
    if method == "item/fileChange/requestApproval" {
        // The paths came with the item (`item/started`), not with the request.
        let paths: Vec<String> = writer
            .tool(&call_id)
            .and_then(|tool| tool.input["paths"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|path| path.as_str().map(str::to_owned))
            .collect();
        if !session.kit_files_in(&paths).is_empty() {
            // A kit document changes only through its kit's tools, so the
            // person is not asked: the edit would break the file or the open
            // editor would overwrite it. The instructions say so to Codex.
            session
                .conn
                .respond(id, Ok(json!({ "decision": "decline" })))
                .await;
            return;
        }
    }
    if writer.tool(&call_id).is_none() {
        let title = params["command"]
            .as_str()
            .or_else(|| params["reason"].as_str())
            .unwrap_or("Codex asks for permission")
            .to_owned();
        let name = if method.contains("fileChange") {
            "agent_edit"
        } else {
            "agent_execute"
        };
        let _ = writer.tool_started(
            &call_id,
            ToolState {
                name: name.to_owned(),
                title,
                input: params.clone(),
                ..ToolState::default()
            },
        );
    }
    let options = standard_options();
    let chosen = writer.ask(&call_id, &options).await;
    let result = match method {
        "item/permissions/requestApproval" => match chosen {
            Some(option) if option.kind.starts_with("allow") => json!({
                "permissions": params["permissions"],
                "scope": if option.kind == "allow_always" { "session" } else { "turn" },
            }),
            _ => json!({ "permissions": {} }),
        },
        _ => {
            json!({ "decision": chosen.map(|option| option.id).unwrap_or_else(|| "cancel".into()) })
        }
    };
    session.conn.respond(id, Ok(result)).await;
}

/// Whether an event or request with `params` names a turn other than `turn`.
fn of_another_turn(params: &Value, turn: &str) -> bool {
    params["turnId"]
        .as_str()
        .or_else(|| params["turn"]["id"].as_str())
        .is_some_and(|id| !turn.is_empty() && id != turn)
}

async fn incoming(
    writer: &mut TurnWriter<'_>,
    session: &CodexSession,
    turn: &mut CodexTurn,
    message: Incoming,
) -> Result<(), String> {
    match message {
        Incoming::Notification { params, .. } if of_another_turn(&params, &turn.id) => Ok(()),
        Incoming::Request { id, params, .. } if of_another_turn(&params, &turn.id) => {
            session.conn.refuse_late(id).await;
            Ok(())
        }
        Incoming::Notification { method, params } => {
            if params["threadId"]
                .as_str()
                .is_some_and(|id| id != session.id)
            {
                return Ok(());
            }
            match method.as_str() {
                "item/agentMessage/delta" => {
                    turn.streamed
                        .insert(params["itemId"].as_str().unwrap_or_default().to_owned());
                    writer.text(params["delta"].as_str().unwrap_or_default())?;
                }
                "item/started" => {
                    let item = &params["item"];
                    if let (Some(id), Some(state)) = (item["id"].as_str(), tool_of(item)) {
                        writer.tool_started(id, state)?;
                    }
                }
                "item/completed" => {
                    let item = &params["item"];
                    let id = item["id"].as_str().unwrap_or_default();
                    if item["type"] == "agentMessage" {
                        if !turn.streamed.contains(id) {
                            writer.text(item["text"].as_str().unwrap_or_default())?;
                        }
                    } else if let Some(state) = tool_of(item) {
                        writer.tool_started(id, state)?;
                        let mut failed = false;
                        writer.tool_update(id, |state| failed = settle(state, item));
                        writer.tool_settled(id, failed)?;
                    }
                }
                "turn/plan/updated" => writer.plan(plan(&params))?,
                "turn/completed" => {
                    let done = &params["turn"];
                    turn.ended = Some(Ok(match done["status"].as_str() {
                        Some("interrupted") => (TurnEndReason::Cancelled, String::new()),
                        Some("failed") => (
                            TurnEndReason::Failed,
                            done["error"]["message"]
                                .as_str()
                                .unwrap_or("Codex could not finish the turn.")
                                .to_owned(),
                        ),
                        _ => (TurnEndReason::Completed, String::new()),
                    }));
                }
                _ => {}
            }
            Ok(())
        }
        Incoming::Request { id, method, params } => {
            match method.as_str() {
                "item/commandExecution/requestApproval"
                | "item/fileChange/requestApproval"
                | "item/permissions/requestApproval" => {
                    approval(writer, session, id, &method, &params).await;
                }
                "mcpServer/elicitation/request" => {
                    session
                        .conn
                        .respond(id, Ok(json!({ "action": "decline" })))
                        .await;
                }
                _ => {
                    session
                        .conn
                        .respond(
                            id,
                            Err(RpcError {
                                code: METHOD_NOT_FOUND,
                                message: format!("Kition does not offer {method}"),
                            }),
                        )
                        .await;
                }
            }
            Ok(())
        }
    }
}

/// Runs one turn: `message` is logged as the user's and sent as the
/// turn's input. Returns how the turn ended and Codex's reply text.
pub async fn run_turn(
    session: &CodexSession,
    io: &TurnIo,
    message: QueuedMessage,
) -> (TurnEndReason, String) {
    let mut writer = TurnWriter::new(io, &session.model);
    let ended = drive(session, &mut writer, message).await;
    writer.finish(ended)
}

/// Resolves when a stopped turn has had its time to end.
async fn overdue(cancel: &kition_harness::cancel::Cancel) {
    cancel.cancelled().await;
    tokio::time::sleep(CANCEL_WAIT).await;
}

async fn drive(
    session: &CodexSession,
    writer: &mut TurnWriter<'_>,
    message: QueuedMessage,
) -> Result<(TurnEndReason, String), String> {
    let input = CodexSession::input(&message.content);
    writer.open(message)?;
    let cancel = writer.io.cancel.clone();
    if cancel.is_cancelled() {
        return Ok((TurnEndReason::Cancelled, String::new()));
    }
    let mut queue = session.incoming.lock().await;
    session.conn.drop_late(&mut queue).await;
    let start = session.conn.request(
        "turn/start",
        json!({
            "threadId": session.id,
            "input": input,
            // Every turn: a model's collaboration-mode text can replace the thread's developer
            // instructions, this context it cannot.
            "additionalContext": session.additional_context(),
        }),
    );
    let started = tokio::select! {
        started = start => started.map_err(|error| format!("Codex: {}", error.message))?,
        () = overdue(&cancel) => {
            session.close();
            return Ok((TurnEndReason::Cancelled, String::new()));
        }
    };
    session.begun.store(true, Ordering::Relaxed);
    let mut turn = CodexTurn {
        id: started["turn"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        streamed: std::collections::HashSet::new(),
        ended: None,
    };
    let mut cancel_sent = false;
    let deadline = tokio::time::sleep(Duration::MAX / 4);
    tokio::pin!(deadline);
    loop {
        if let Some(ended) = turn.ended.take() {
            return ended;
        }
        tokio::select! {
            biased;
            () = cancel.cancelled(), if !cancel_sent => {
                cancel_sent = true;
                let overdue = tokio::time::Instant::now() + CANCEL_WAIT;
                deadline.as_mut().reset(overdue);
                let stop = session
                    .conn
                    .request("turn/interrupt", json!({ "threadId": session.id, "turnId": turn.id }));
                let _ = tokio::time::timeout_at(overdue, stop).await;
            },
            () = &mut deadline => {
                // Codex still works on this turn: the next one gets a new process.
                session.close();
                return Ok((TurnEndReason::Cancelled, String::new()));
            },
            message = queue.recv() => match message {
                Some(message) => incoming(writer, session, &mut turn, message).await?,
                None => return Err("Codex stopped.".to_owned()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use kition_harness::cancel::Cancel;
    use kition_harness::driver::Live;
    use kition_harness::events::{ApprovalOutcome, EventBody, MessageSource};
    use kition_harness::log::{MemoryLog, SessionLog};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::sync::oneshot;

    use super::super::turn::Ask;
    use super::*;

    /// A scripted App Server on in-memory pipes: answers the handshake and
    /// `thread/start`, then plays `script` after `turn/start`; `"wait"`
    /// waits for the client's next message (an approval answer).
    fn fake_codex(
        script: Vec<Value>,
        signed_in: bool,
    ) -> (
        Arc<Connection>,
        mpsc::UnboundedReceiver<Incoming>,
        mpsc::UnboundedReceiver<Value>,
    ) {
        let (client_write, server_read) = tokio::io::duplex(1 << 16);
        let (server_write, client_read) = tokio::io::duplex(1 << 16);
        let (conn, incoming) = Connection::over(Box::new(client_write), client_read, None);
        let (seen_tx, seen_rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut lines = BufReader::new(server_read).lines();
            let mut out = server_write;
            let mut send = async |value: Value| {
                let mut line = serde_json::to_vec(&value).unwrap_or_default();
                line.push(b'\n');
                let _ = out.write_all(&line).await;
            };
            while let Ok(Some(line)) = lines.next_line().await {
                let message: Value = serde_json::from_str(&line).unwrap_or_default();
                let _ = seen_tx.send(message.clone());
                let id = message["id"].clone();
                let reply = match message["method"].as_str() {
                    Some("initialize") => json!({ "userAgent": "fake" }),
                    Some("account/read") if signed_in => {
                        json!({ "account": { "type": "chatgpt" }, "requiresOpenaiAuth": true })
                    }
                    Some("account/read") => json!({ "account": null, "requiresOpenaiAuth": true }),
                    Some("thread/start") => {
                        json!({ "thread": { "id": "th1" }, "model": "gpt-test" })
                    }
                    Some("thread/resume") => {
                        send(json!({ "id": id, "error": { "code": -32600, "message": "no thread th0" } })).await;
                        continue;
                    }
                    Some("turn/start") => {
                        send(json!({ "id": id, "result": { "turn": { "id": "tu1", "status": "inProgress" } } })).await;
                        for step in &script {
                            if step == &json!("wait") {
                                if let Ok(Some(answer)) = lines.next_line().await {
                                    let _ = seen_tx
                                        .send(serde_json::from_str(&answer).unwrap_or_default());
                                }
                                continue;
                            }
                            send(step.clone()).await;
                        }
                        continue;
                    }
                    _ => continue,
                };
                send(json!({ "id": id, "result": reply })).await;
            }
        });
        (conn, incoming, seen_rx)
    }

    fn note(method: &str, params: Value) -> Value {
        let mut params = params;
        params["threadId"] = json!("th1");
        params["turnId"] = json!("tu1");
        json!({ "method": method, "params": params })
    }

    fn completed(status: &str) -> Value {
        note(
            "turn/completed",
            json!({ "turn": { "id": "tu1", "status": status } }),
        )
    }

    async fn open(script: Vec<Value>) -> (CodexSession, mpsc::UnboundedReceiver<Value>) {
        let (conn, incoming, seen) = fake_codex(script, true);
        let session = CodexSession::open(
            conn,
            incoming,
            OpenOptions {
                cwd: Path::new("/tmp"),
                mcp: Some(("http://127.0.0.1:1/mcp", "tok")),
                context_url: Some("http://127.0.0.1:1/agent/sessions/1/mcp"),
                resume: None,
                ephemeral: false,
                kits: guide::sample_kits(),
            },
        )
        .await
        .unwrap_or_else(|error| panic!("{error}"));
        (session, seen)
    }

    fn io(log: Arc<MemoryLog>, ask: Ask) -> TurnIo {
        TurnIo {
            log,
            key: "agent-session:1".into(),
            live: Arc::new(|_: Live| {}),
            revision: Arc::default(),
            provider: "codex".into(),
            cancel: Cancel::default(),
            ask,
        }
    }

    fn message(text: &str) -> QueuedMessage {
        QueuedMessage {
            id: "m1".into(),
            content: vec![ContentBlock::text(text)],
            source: MessageSource::user(),
        }
    }

    fn never() -> Ask {
        Arc::new(|_: &str| oneshot::channel().1)
    }

    fn events(log: &MemoryLog) -> Vec<EventBody> {
        log.read("agent-session:1")
            .unwrap_or_default()
            .into_iter()
            .map(|event| event.body)
            .collect()
    }

    fn check_contract(log: &MemoryLog) {
        let schema: Value = serde_json::from_str(include_str!(
            "../../../../contracts/runtime/agent-session-events.schema.json"
        ))
        .unwrap_or_else(|error| panic!("{error}"));
        let validator =
            jsonschema::validator_for(&schema).unwrap_or_else(|error| panic!("{error}"));
        let page = json!({ "items": log.read("agent-session:1").unwrap_or_default() });
        let errors: Vec<String> = validator
            .iter_errors(&page)
            .map(|error| format!("{error} at {}", error.instance_path()))
            .collect();
        assert!(errors.is_empty(), "{}", errors.join("; "));
    }

    #[tokio::test]
    async fn a_thread_starts_with_kition_tools_and_the_turn_is_logged() {
        let (session, mut seen) = open(vec![
            note("item/agentMessage/delta", json!({ "itemId": "a1", "delta": "Running " })),
            note("item/agentMessage/delta", json!({ "itemId": "a1", "delta": "tests." })),
            note("item/completed", json!({ "item": { "type": "agentMessage", "id": "a1", "text": "Running tests." } })),
            note("item/started", json!({ "item": { "type": "commandExecution", "id": "c1", "command": "pnpm test", "cwd": "/tmp", "status": "inProgress" } })),
            note("item/completed", json!({ "item": { "type": "commandExecution", "id": "c1", "command": "pnpm test", "cwd": "/tmp", "status": "completed", "aggregatedOutput": "ok", "exitCode": 0 } })),
            note("turn/plan/updated", json!({ "plan": [{ "step": "Run tests", "status": "completed" }] })),
            note("item/completed", json!({ "item": { "type": "agentMessage", "id": "a2", "text": "All green." } })),
            completed("completed"),
        ])
        .await;
        assert_eq!(
            (session.id.as_str(), session.model.as_str()),
            ("th1", "gpt-test")
        );
        let mut start = Value::Null;
        while let Ok(message) = seen.try_recv() {
            if message["method"] == "thread/start" {
                start = message["params"].clone();
            }
        }
        assert_eq!(
            start["config"]["mcp_servers"]["kition"]["http_headers"]["Kition-Token"],
            "tok"
        );
        assert_eq!(start["approvalPolicy"], "on-request");
        let log = Arc::new(MemoryLog::default());
        let (reason, reply) =
            run_turn(&session, &io(log.clone(), never()), message("test it")).await;
        assert_eq!(reason, TurnEndReason::Completed);
        assert_eq!(reply, "Running tests.All green.");
        check_contract(&log);
        let kinds: Vec<&str> = events(&log).iter().map(EventBody::kind).collect();
        assert_eq!(
            kinds,
            vec![
                "agent/inbox/spliced",
                "turn/start",
                "agent/inbox/spliced",
                "step/start",
                "user/message",
                "assistant/message",
                "tool/call",
                "tool/result",
                "todo/write",
                "step/end",
                "step/start",
                "assistant/message",
                "step/end",
                "turn/end",
            ]
        );
        let result = events(&log).into_iter().find_map(|event| match event {
            EventBody::ToolResult { name, value, .. } => {
                Some((name, value["output"]["output"].clone()))
            }
            _ => None,
        });
        assert_eq!(result, Some(("agent_execute".into(), json!("ok"))));
    }

    #[tokio::test]
    async fn a_command_approval_waits_for_the_user_and_sends_the_decision() {
        let (session, mut seen) = open(vec![
            json!({ "id": 90, "method": "item/commandExecution/requestApproval", "params": {
                "threadId": "th1", "turnId": "tu1", "itemId": "c1", "startedAtMs": 1, "command": "rm -rf dist", "reason": "outside the sandbox",
            }}),
            json!("wait"),
            completed("completed"),
        ])
        .await;
        let log = Arc::new(MemoryLog::default());
        let ask: Ask = Arc::new(|call_id: &str| {
            assert_eq!(call_id, "c1");
            let (tx, rx) = oneshot::channel();
            let _ = tx.send("acceptForSession".to_owned());
            rx
        });
        let (reason, _) = run_turn(&session, &io(log.clone(), ask), message("clean")).await;
        assert_eq!(reason, TurnEndReason::Completed);
        check_contract(&log);
        assert!(events(&log).iter().any(|event| matches!(
            event,
            EventBody::ApprovalDecided {
                outcome: ApprovalOutcome::AllowedOnce,
                ..
            }
        )));
        let mut answer = None;
        while let Ok(message) = seen.try_recv() {
            if message["id"] == 90 {
                answer = Some(message["result"].clone());
            }
        }
        assert_eq!(answer, Some(json!({ "decision": "acceptForSession" })));
    }

    #[tokio::test]
    async fn a_failed_turn_carries_codex_s_message() {
        let (session, _seen) = open(vec![note(
            "turn/completed",
            json!({ "turn": { "id": "tu1", "status": "failed", "error": { "message": "usage limit reached" } } }),
        )])
        .await;
        let log = Arc::new(MemoryLog::default());
        let (reason, _) = run_turn(&session, &io(log.clone(), never()), message("hi")).await;
        assert_eq!(reason, TurnEndReason::Failed);
        assert!(events(&log).iter().any(|event| matches!(
            event,
            EventBody::TurnEnd { error, .. } if error == "usage limit reached"
        )));
    }

    #[tokio::test]
    async fn a_signed_out_codex_says_how_to_sign_in() {
        let (conn, incoming, _seen) = fake_codex(Vec::new(), false);
        let opened = CodexSession::open(
            conn,
            incoming,
            OpenOptions {
                cwd: Path::new("/tmp"),
                mcp: None,
                context_url: None,
                resume: None,
                ephemeral: false,
                kits: Vec::new(),
            },
        )
        .await;
        assert_eq!(opened.err().as_deref(), Some(SIGN_IN));
    }

    fn sent(seen: &mut mpsc::UnboundedReceiver<Value>) -> Vec<Value> {
        let mut all = Vec::new();
        while let Ok(message) = seen.try_recv() {
            all.push(message);
        }
        all
    }

    #[tokio::test]
    async fn codex_reads_the_workspace_and_is_told_to_change_documents_through_kition() {
        let (session, mut seen) = open(vec![completed("completed")]).await;
        let log = Arc::new(MemoryLog::default());
        run_turn(&session, &io(log.clone(), never()), message("what is this")).await;
        let sent = sent(&mut seen);
        let find = |method: &str| {
            sent.iter()
                .find(|message| message["method"] == method)
                .map(|message| message["params"].clone())
                .unwrap_or_default()
        };
        assert_eq!(find("initialize")["capabilities"]["experimentalApi"], true);
        let start = find("thread/start");
        assert_eq!(start["sandbox"], "read-only");
        assert_eq!(start["config"]["project_doc_max_bytes"], 0);
        assert_eq!(
            start["config"]["mcp_servers"]["kition"]["omit_tools_from"],
            json!(["code_mode", "deferred"])
        );
        assert_eq!(
            start["config"]["mcp_servers"]["kition-context"]["url"],
            "http://127.0.0.1:1/agent/sessions/1/mcp"
        );
        assert_eq!(
            start["config"]["plugins"]["presentations@openai-primary-runtime"]["enabled"],
            false
        );
        let instructions = start["developerInstructions"].as_str().unwrap_or_default();
        assert!(
            instructions.contains("- Doc: .kdoc, .docx -> `doc_*`"),
            "{instructions}"
        );
        let context = &find("turn/start")["additionalContext"]["kition_01"];
        assert_eq!(context["kind"], "application");
        assert_eq!(context["value"], instructions);
    }

    #[tokio::test]
    async fn an_edit_to_a_kit_document_is_declined_without_asking() {
        let (session, mut seen) = open(vec![
            note("item/started", json!({ "item": { "type": "fileChange", "id": "f1", "status": "inProgress",
                "changes": [{ "path": "/tmp/Getting Started/Quarterly report.docx", "kind": { "type": "update" }, "diff": "" }] } })),
            json!({ "id": 91, "method": "item/fileChange/requestApproval", "params": {
                "threadId": "th1", "turnId": "tu1", "itemId": "f1", "startedAtMs": 1,
            }}),
            json!("wait"),
            completed("completed"),
        ])
        .await;
        let log = Arc::new(MemoryLog::default());
        // Asking would wait forever: the test ends only if no one is asked.
        let (reason, _) = run_turn(&session, &io(log.clone(), never()), message("edit it")).await;
        assert_eq!(reason, TurnEndReason::Completed);
        let answer = sent(&mut seen)
            .into_iter()
            .find(|message| message["id"] == 91)
            .map(|message| message["result"].clone());
        assert_eq!(answer, Some(json!({ "decision": "decline" })));
    }

    #[tokio::test]
    async fn an_edit_to_a_text_file_still_asks_the_person() {
        let (session, mut seen) = open(vec![
            note("item/started", json!({ "item": { "type": "fileChange", "id": "f2", "status": "inProgress",
                "changes": [{ "path": "/tmp/notes/todo.txt", "kind": { "type": "update" }, "diff": "" }] } })),
            json!({ "id": 92, "method": "item/fileChange/requestApproval", "params": {
                "threadId": "th1", "turnId": "tu1", "itemId": "f2", "startedAtMs": 1,
            }}),
            json!("wait"),
            completed("completed"),
        ])
        .await;
        let log = Arc::new(MemoryLog::default());
        let ask: Ask = Arc::new(|call_id: &str| {
            assert_eq!(call_id, "f2");
            let (tx, rx) = oneshot::channel();
            let _ = tx.send("accept".to_owned());
            rx
        });
        run_turn(&session, &io(log.clone(), ask), message("edit todo")).await;
        let answer = sent(&mut seen)
            .into_iter()
            .find(|message| message["id"] == 92)
            .map(|message| message["result"].clone());
        assert_eq!(answer, Some(json!({ "decision": "accept" })));
    }

    #[tokio::test]
    async fn a_thread_that_cannot_be_resumed_is_not_replaced_by_a_new_one() {
        let (conn, incoming, mut seen) = fake_codex(Vec::new(), true);
        let opened = CodexSession::open(
            conn,
            incoming,
            OpenOptions {
                cwd: Path::new("/tmp"),
                mcp: None,
                context_url: None,
                resume: Some("th0"),
                ephemeral: false,
                kits: Vec::new(),
            },
        )
        .await;
        let error = opened.err().unwrap_or_default();
        assert!(
            error.contains("Codex could not reopen this chat's conversation: no thread th0."),
            "{error}"
        );
        let sent = sent(&mut seen);
        assert!(!sent.iter().any(|sent| sent["method"] == "thread/start"));
    }

    #[tokio::test]
    async fn events_of_an_earlier_turn_are_not_this_one_s() {
        let earlier = |method: &str, params: Value| {
            let mut event = note(method, params);
            event["params"]["turnId"] = json!("tu0");
            event
        };
        let (session, mut seen) = open(vec![
            earlier(
                "item/agentMessage/delta",
                json!({ "itemId": "a0", "delta": "Old. " }),
            ),
            json!({ "method": "turn/completed", "params": {
                "threadId": "th1", "turn": { "id": "tu0", "status": "interrupted" },
            }}),
            json!({ "id": 93, "method": "item/commandExecution/requestApproval", "params": {
                "threadId": "th1", "turnId": "tu0", "itemId": "c0", "command": "rm old",
            }}),
            json!("wait"),
            note(
                "item/agentMessage/delta",
                json!({ "itemId": "a1", "delta": "New." }),
            ),
            completed("completed"),
        ])
        .await;
        let log = Arc::new(MemoryLog::default());
        let ask: Ask = Arc::new(|call_id: &str| panic!("asked about {call_id}"));
        let (reason, reply) = run_turn(&session, &io(log.clone(), ask), message("go on")).await;
        assert_eq!((reason, reply.as_str()), (TurnEndReason::Completed, "New."));
        let answer = sent(&mut seen)
            .into_iter()
            .find(|message| message["id"] == 93);
        assert!(answer.is_some_and(|answer| answer["error"].is_object()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_that_codex_does_not_answer_ends_the_turn() {
        let (session, mut seen) = open(vec![note(
            "item/agentMessage/delta",
            json!({ "itemId": "a1", "delta": "Working" }),
        )])
        .await;
        let log = Arc::new(MemoryLog::default());
        let io = io(log.clone(), never());
        let cancel = io.cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            cancel.cancel();
        });
        let turn = run_turn(&session, &io, message("go"));
        let ended = tokio::time::timeout(Duration::from_secs(60), turn).await;
        assert_eq!(
            ended.ok(),
            Some((TurnEndReason::Cancelled, "Working".into()))
        );
        let sent = sent(&mut seen);
        assert!(sent.iter().any(|sent| sent["method"] == "turn/interrupt"));
    }
}
