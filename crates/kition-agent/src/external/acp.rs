//! One ACP agent session and its turns: the agent's `session/update`
//! notifications and permission requests, written by `TurnWriter`.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kition_harness::events::{
    ApprovalOption, ContentBlock, QueuedMessage, TodoItem, TodoStatus, TurnEndReason,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::cannot_reopen;
use super::rpc::{AUTH_REQUIRED, Connection, Incoming, RpcError};
pub use super::turn::{Ask, TurnIo};
use super::turn::{ToolState, TurnWriter};

/// The ACP version Kition speaks.
pub const PROTOCOL_VERSION: i64 = 1;
/// How long a stopped turn waits for the agent to end its prompt.
const CANCEL_WAIT: Duration = Duration::from_secs(15);
const METHOD_NOT_FOUND: i64 = -32601;

/// A live agent process with one ACP session open.
pub struct AcpSession {
    conn: Arc<Connection>,
    incoming: tokio::sync::Mutex<mpsc::UnboundedReceiver<Incoming>>,
    /// The ACP session id, saved on the Kition session to resume it.
    pub id: String,
    /// Set once the agent has a message of the conversation.
    pub(super) begun: AtomicBool,
    /// The model the agent reported, logged on each reply.
    pub model: String,
    image_prompts: bool,
    /// Kition's instructions, put before the first prompt when the agent
    /// takes no instructions with its session.
    preamble: std::sync::Mutex<Option<String>>,
}

/// Where and how a session opens.
pub struct OpenOptions<'a> {
    /// The agent's id in Kition (`grok`, `gemini`).
    pub id: &'a str,
    pub name: &'a str,
    pub sign_in: &'a str,
    pub cwd: &'a Path,
    /// ACP `McpServer` entries: Kition's own tools.
    pub mcp_servers: Value,
    /// A session id from an earlier process, to load. An agent that cannot
    /// load it opens no session: a new one would know nothing of the chat.
    pub resume: Option<&'a str>,
    /// What Kition tells the agent (`guide::instructions`); empty for none.
    pub instructions: &'a str,
}

/// Where an agent takes Kition's instructions with its session, as its
/// `initialize` answer says (the same routes Orca uses).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstructionsRoute {
    /// Grok: `_meta.rules` on `session/new`; Grok keeps them with the
    /// session, so a loaded session has them already.
    GrokRules,
    /// Antigravity: `_meta.antigravity.systemPrompt.append` on every
    /// `session/new` and `session/load`.
    AntigravityAppend,
    /// Neither: the text goes before the first prompt of a new session.
    FirstPrompt,
}

fn instructions_route(id: &str, capabilities: &Value) -> InstructionsRoute {
    if capabilities["_meta"]["antigravity"]["systemPrompt"]["append"] == true {
        InstructionsRoute::AntigravityAppend
    } else if id == "grok" {
        InstructionsRoute::GrokRules
    } else {
        InstructionsRoute::FirstPrompt
    }
}

/// The `_meta` of `session/new` (or `session/load`, when `loading`).
fn session_meta(route: InstructionsRoute, instructions: &str, loading: bool) -> Option<Value> {
    if instructions.is_empty() {
        return None;
    }
    match route {
        InstructionsRoute::GrokRules if !loading => Some(json!({ "rules": instructions })),
        InstructionsRoute::AntigravityAppend => {
            Some(json!({ "antigravity": { "systemPrompt": { "append": instructions } } }))
        }
        _ => None,
    }
}

/// The session request's params, with `_meta` when the agent takes instructions there.
fn session_params(mut params: Value, meta: Option<Value>) -> Value {
    if let Some(meta) = meta {
        params["_meta"] = meta;
    }
    params
}

fn asks_to_sign_in(error: &RpcError) -> bool {
    error.code == AUTH_REQUIRED || error.message.to_lowercase().contains("auth")
}

fn friendly(error: RpcError, options: &OpenOptions<'_>) -> String {
    if asks_to_sign_in(&error) {
        format!(
            "Sign in to {} first: run `{}` in a terminal, then send your message again.",
            options.name, options.sign_in
        )
    } else {
        format!("{}: {}", options.name, error.message)
    }
}

impl AcpSession {
    /// Initializes the agent on `conn` and opens (or loads) a session.
    pub async fn open(
        conn: Arc<Connection>,
        incoming: mpsc::UnboundedReceiver<Incoming>,
        options: OpenOptions<'_>,
    ) -> Result<Self, String> {
        let init = conn
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "clientCapabilities": {
                        "fs": { "readTextFile": false, "writeTextFile": false },
                        "terminal": false,
                    },
                    "clientInfo": { "name": "Kition", "version": env!("CARGO_PKG_VERSION") },
                }),
            )
            .await
            .map_err(|error| friendly(error, &options))?;
        let version = init["protocolVersion"].as_i64().unwrap_or_default();
        if version != PROTOCOL_VERSION {
            return Err(format!(
                "{} speaks ACP version {version}; Kition speaks version {PROTOCOL_VERSION}. Update {}.",
                options.name, options.name
            ));
        }
        let capabilities = &init["agentCapabilities"];
        let image_prompts = capabilities["promptCapabilities"]["image"]
            .as_bool()
            .unwrap_or(false);
        let cwd = options.cwd.to_string_lossy().into_owned();
        let route = instructions_route(options.id, capabilities);
        // Kition's MCP server speaks HTTP; an agent that cannot reach one gets none.
        let mcp_servers = if capabilities["mcpCapabilities"]["http"] == true {
            options.mcp_servers.clone()
        } else {
            json!([])
        };
        let mut incoming = incoming;
        let loaded = match options.resume {
            Some(_) if capabilities["loadSession"] != true => {
                let reason = "this version of it cannot open an earlier one";
                return Err(cannot_reopen(options.name, reason));
            }
            Some(id) => {
                let result = conn
                    .request(
                        "session/load",
                        session_params(
                            json!({ "sessionId": id, "cwd": cwd, "mcpServers": mcp_servers }),
                            session_meta(route, options.instructions, true),
                        ),
                    )
                    .await
                    .map_err(|error| {
                        if asks_to_sign_in(&error) {
                            friendly(error, &options)
                        } else {
                            cannot_reopen(options.name, &error.message)
                        }
                    })?;
                // The agent replays the conversation as updates; the log
                // already has it.
                while incoming.try_recv().is_ok() {}
                Some((id.to_owned(), result))
            }
            None => None,
        };
        let mut preamble = None;
        let (id, result) = match loaded {
            Some(loaded) => loaded,
            None => {
                if route == InstructionsRoute::FirstPrompt && !options.instructions.is_empty() {
                    preamble = Some(options.instructions.to_owned());
                }
                let result = conn
                    .request(
                        "session/new",
                        session_params(
                            json!({ "cwd": cwd, "mcpServers": mcp_servers }),
                            session_meta(route, options.instructions, false),
                        ),
                    )
                    .await
                    .map_err(|error| friendly(error, &options))?;
                let id = result["sessionId"].as_str().unwrap_or_default().to_owned();
                if id.is_empty() {
                    return Err(format!("{} did not open a session.", options.name));
                }
                while incoming.try_recv().is_ok() {}
                (id, result)
            }
        };
        Ok(Self {
            conn,
            incoming: tokio::sync::Mutex::new(incoming),
            id,
            begun: AtomicBool::new(options.resume.is_some()),
            model: result["models"]["currentModelId"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            image_prompts,
            preamble: std::sync::Mutex::new(preamble),
        })
    }

    pub fn is_alive(&self) -> bool {
        self.conn.is_alive()
    }

    /// Stops the agent process.
    pub fn close(&self) {
        self.conn.kill();
    }

    /// The ACP prompt of a turn: its text, and its images when the agent
    /// takes them.
    pub fn prompt_blocks(&self, content: &[ContentBlock]) -> Vec<Value> {
        content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(json!({ "type": "text", "text": text })),
                ContentBlock::Image { url } if self.image_prompts => {
                    let (meta, data) = url.strip_prefix("data:")?.split_once(',')?;
                    let mime = meta.strip_suffix(";base64")?;
                    Some(json!({ "type": "image", "mimeType": mime, "data": data }))
                }
                ContentBlock::Image { .. } => None,
            })
            .collect()
    }
}

/// Turns one `session/update` into the log.
fn update(writer: &mut TurnWriter<'_>, params: &Value) -> Result<(), String> {
    let update = &params["update"];
    match update["sessionUpdate"].as_str().unwrap_or_default() {
        "agent_message_chunk" => {
            if update["content"]["type"] == "text" {
                writer.text(update["content"]["text"].as_str().unwrap_or_default())?;
            }
            Ok(())
        }
        "tool_call" | "tool_call_update" => tool_call(writer, update),
        "plan" => writer.plan(plan(update)),
        _ => Ok(()),
    }
}

fn plan(update: &Value) -> Vec<TodoItem> {
    update["entries"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| TodoItem {
                    content: entry["content"].as_str().unwrap_or_default().to_owned(),
                    status: match entry["status"].as_str() {
                        Some("completed") => TodoStatus::Completed,
                        Some("in_progress") => TodoStatus::InProgress,
                        _ => TodoStatus::Pending,
                    },
                })
                .collect()
        })
        .unwrap_or_default()
}

fn tool_call(writer: &mut TurnWriter<'_>, update: &Value) -> Result<(), String> {
    let call_id = update["toolCallId"].as_str().unwrap_or_default();
    if call_id.is_empty() {
        return Ok(());
    }
    if writer.tool(call_id).is_none() {
        let mut state = ToolState::default();
        merge(&mut state, update);
        writer.tool_started(call_id, state)?;
    } else {
        writer.tool_update(call_id, |state| merge(state, update));
    }
    match update["status"].as_str() {
        Some("completed") => writer.tool_settled(call_id, false),
        Some("failed") => writer.tool_settled(call_id, true),
        _ => Ok(()),
    }
}

/// Asks the user about one permission request and answers the agent.
async fn permission(writer: &mut TurnWriter<'_>, session: &AcpSession, id: Value, params: &Value) {
    let call = &params["toolCall"];
    let call_id = call["toolCallId"].as_str().unwrap_or_default().to_owned();
    if writer.tool(&call_id).is_none() {
        let _ = tool_call(writer, call);
    }
    let options: Vec<ApprovalOption> = params["options"]
        .as_array()
        .map(|options| {
            options
                .iter()
                .map(|option| ApprovalOption {
                    id: option["optionId"].as_str().unwrap_or_default().to_owned(),
                    name: option["name"].as_str().unwrap_or_default().to_owned(),
                    kind: option["kind"].as_str().unwrap_or_default().to_owned(),
                })
                .collect()
        })
        .unwrap_or_default();
    let result = match writer.ask(&call_id, &options).await {
        Some(option) => json!({ "outcome": { "outcome": "selected", "optionId": option.id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    };
    session.conn.respond(id, Ok(result)).await;
}

async fn incoming(
    writer: &mut TurnWriter<'_>,
    session: &AcpSession,
    message: Incoming,
) -> Result<(), String> {
    match message {
        Incoming::Notification { method, params } if method == "session/update" => {
            if params["sessionId"].as_str() == Some(session.id.as_str()) {
                update(writer, &params)?;
            }
            Ok(())
        }
        Incoming::Notification { .. } => Ok(()),
        Incoming::Request { id, method, params } => {
            if method == "session/request_permission" {
                permission(writer, session, id, &params).await;
            } else {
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
            Ok(())
        }
    }
}

fn merge(state: &mut ToolState, update: &Value) {
    if let Some(title) = update["title"].as_str() {
        state.title = title.to_owned();
    }
    if let Some(kind) = update["kind"].as_str() {
        state.name = format!("agent_{kind}");
    }
    if state.name.is_empty() {
        state.name = "agent_other".into();
    }
    if !update["rawInput"].is_null() {
        state.input = update["rawInput"].clone();
    }
    if !update["rawOutput"].is_null() {
        state.output = update["rawOutput"].clone();
    }
    if let Some(content) = update["content"].as_array() {
        state.content = content
            .iter()
            .filter_map(|item| match item["type"].as_str() {
                Some("content") => item["content"]["text"].as_str().map(str::to_owned),
                Some("diff") => item["path"].as_str().map(|path| format!("Edited {path}")),
                _ => None,
            })
            .collect();
    }
}

/// How a prompt's `stopReason` ends the turn.
fn end_reason(stop: &str) -> (TurnEndReason, String) {
    match stop {
        "cancelled" => (TurnEndReason::Cancelled, String::new()),
        "refusal" => (
            TurnEndReason::Failed,
            "The agent refused to continue.".into(),
        ),
        _ => (TurnEndReason::Completed, String::new()),
    }
}

/// Runs one turn: `message` is logged as the user's and sent as the
/// prompt. Returns how the turn ended and the agent's reply text.
pub async fn run_turn(
    session: &AcpSession,
    io: &TurnIo,
    message: QueuedMessage,
) -> (TurnEndReason, String) {
    let mut writer = TurnWriter::new(io, &session.model);
    let ended = drive(session, &mut writer, message).await;
    writer.finish(ended.map(|stop| end_reason(&stop)))
}

async fn drive(
    session: &AcpSession,
    writer: &mut TurnWriter<'_>,
    message: QueuedMessage,
) -> Result<String, String> {
    let mut prompt = session.prompt_blocks(&message.content);
    writer.open(message)?;
    let cancel = writer.io.cancel.clone();
    if cancel.is_cancelled() {
        return Ok("cancelled".to_owned());
    }
    let preamble = session
        .preamble
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(preamble) = preamble {
        // Sent to the agent, not logged: the log keeps what the person wrote.
        prompt.insert(0, json!({ "type": "text", "text": preamble }));
    }
    let mut queue = session.incoming.lock().await;
    session.conn.drop_late(&mut queue).await;
    let request = session.conn.request(
        "session/prompt",
        json!({ "sessionId": session.id, "prompt": prompt }),
    );
    tokio::pin!(request);
    let had_begun = session.begun.swap(true, Ordering::Relaxed);
    let mut heard = false;
    let mut cancel_sent = false;
    let deadline = tokio::time::sleep(Duration::MAX / 4);
    tokio::pin!(deadline);
    let result = loop {
        tokio::select! {
            biased;
            () = cancel.cancelled(), if !cancel_sent => {
                cancel_sent = true;
                let overdue = tokio::time::Instant::now() + CANCEL_WAIT;
                deadline.as_mut().reset(overdue);
                let stop = session.conn.notify("session/cancel", json!({ "sessionId": session.id }));
                let _ = tokio::time::timeout_at(overdue, stop).await;
            },
            () = &mut deadline => {
                // It still works on this turn: the next one gets a new process.
                session.close();
                return Ok("cancelled".to_owned());
            },
            message = queue.recv() => match message {
                Some(message) => {
                    heard = true;
                    incoming(writer, session, message).await?;
                }
                None => break Err(RpcError { code: -32099, message: "the agent stopped".into() }),
            },
            result = &mut request => {
                if result.is_err() && !heard {
                    // It did not take the message.
                    session.begun.store(had_begun, Ordering::Relaxed);
                }
                break result;
            }
        }
    };
    // Updates sent before the response are already queued.
    while let Ok(message) = queue.try_recv() {
        incoming(writer, session, message).await?;
    }
    match result {
        Ok(result) => Ok(result["stopReason"]
            .as_str()
            .unwrap_or("end_turn")
            .to_owned()),
        Err(_) if cancel.is_cancelled() => Ok("cancelled".to_owned()),
        Err(error) => Err(error.message),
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

    use super::*;

    /// A scripted ACP agent on in-memory pipes: answers `initialize` and
    /// `session/new`, then plays `script` for each prompt.
    fn fake_agent(
        script: Vec<Value>,
    ) -> (
        Arc<Connection>,
        mpsc::UnboundedReceiver<Incoming>,
        mpsc::UnboundedReceiver<Value>,
    ) {
        fake_agent_with(
            script,
            json!({ "loadSession": false, "promptCapabilities": { "image": true } }),
        )
    }

    /// [`fake_agent`] whose `initialize` answers `capabilities`.
    fn fake_agent_with(
        script: Vec<Value>,
        capabilities: Value,
    ) -> (
        Arc<Connection>,
        mpsc::UnboundedReceiver<Incoming>,
        mpsc::UnboundedReceiver<Value>,
    ) {
        let (client_write, agent_read) = tokio::io::duplex(1 << 16);
        let (agent_write, client_read) = tokio::io::duplex(1 << 16);
        let (conn, incoming) = Connection::over(Box::new(client_write), client_read, None);
        let (seen_tx, seen_rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut lines = BufReader::new(agent_read).lines();
            let mut out = agent_write;
            let mut send = async |value: Value| {
                let mut line = serde_json::to_vec(&value).unwrap_or_default();
                line.push(b'\n');
                let _ = out.write_all(&line).await;
            };
            while let Ok(Some(line)) = lines.next_line().await {
                let message: Value = serde_json::from_str(&line).unwrap_or_default();
                let _ = seen_tx.send(message.clone());
                let id = message["id"].clone();
                match message["method"].as_str() {
                    Some("initialize") => {
                        send(json!({ "jsonrpc": "2.0", "id": id, "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": capabilities,
                        }}))
                        .await;
                    }
                    Some("session/new") => {
                        send(json!({ "jsonrpc": "2.0", "id": id, "result": {
                            "sessionId": "s1", "models": { "currentModelId": "m1" },
                        }}))
                        .await;
                    }
                    Some("session/prompt") => {
                        for step in script.iter().filter(|step| step["after"].is_null()) {
                            if step == &json!("wait") {
                                // Waits for the client's answer to the permission request.
                                if let Ok(Some(answer)) = lines.next_line().await {
                                    let _ = seen_tx
                                        .send(serde_json::from_str(&answer).unwrap_or_default());
                                }
                                continue;
                            }
                            send(step.clone()).await;
                        }
                        send(json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }))
                            .await;
                        // What an agent still sends when its turn has ended.
                        for step in script.iter().filter(|step| !step["after"].is_null()) {
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            send(step["after"].clone()).await;
                        }
                    }
                    _ => {}
                }
            }
        });
        (conn, incoming, seen_rx)
    }

    fn update(update: Value) -> Value {
        json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s1", "update": update } })
    }

    fn chunk(text: &str) -> Value {
        update(
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } }),
        )
    }

    async fn open(script: Vec<Value>) -> (AcpSession, mpsc::UnboundedReceiver<Value>) {
        let (conn, incoming, seen) = fake_agent(script);
        let session = AcpSession::open(
            conn,
            incoming,
            OpenOptions {
                id: "fake",
                name: "Fake",
                sign_in: "fake login",
                cwd: Path::new("/tmp"),
                mcp_servers: json!([]),
                resume: None,
                instructions: "",
            },
        )
        .await
        .unwrap_or_else(|error| panic!("{error}"));
        (session, seen)
    }

    /// Opens a session with agent `id`, whose `initialize` answers `capabilities`, and
    /// Kition's instructions and MCP server; returns what the agent was sent.
    async fn open_as(
        id: &str,
        capabilities: Value,
    ) -> (AcpSession, mpsc::UnboundedReceiver<Value>) {
        let (conn, incoming, seen) = fake_agent_with(vec![], capabilities);
        let session = AcpSession::open(
            conn,
            incoming,
            OpenOptions {
                id,
                name: "Fake",
                sign_in: "fake login",
                cwd: Path::new("/tmp"),
                mcp_servers: json!([{ "type": "http", "name": "kition", "url": "http://127.0.0.1:1/mcp", "headers": [] }]),
                resume: None,
                instructions: "Use doc_run.",
            },
        )
        .await
        .unwrap_or_else(|error| panic!("{error}"));
        (session, seen)
    }

    fn sent(seen: &mut mpsc::UnboundedReceiver<Value>, method: &str) -> Vec<Value> {
        let mut found = Vec::new();
        while let Ok(message) = seen.try_recv() {
            if message["method"] == method {
                found.push(message["params"].clone());
            }
        }
        found
    }

    #[tokio::test]
    async fn antigravity_gets_the_instructions_appended_to_its_system_prompt() {
        let (_session, mut seen) = open_as(
            "gemini",
            json!({ "mcpCapabilities": { "http": true },
                "_meta": { "antigravity": { "systemPrompt": { "append": true } } } }),
        )
        .await;
        let new = sent(&mut seen, "session/new");
        assert_eq!(
            new[0]["_meta"]["antigravity"]["systemPrompt"]["append"],
            "Use doc_run."
        );
        assert_eq!(new[0]["mcpServers"][0]["name"], "kition");
    }

    #[tokio::test]
    async fn grok_gets_the_instructions_as_session_rules() {
        let (_session, mut seen) =
            open_as("grok", json!({ "mcpCapabilities": { "http": true } })).await;
        let new = sent(&mut seen, "session/new");
        assert_eq!(new[0]["_meta"]["rules"], "Use doc_run.");
    }

    #[tokio::test]
    async fn another_agent_gets_the_instructions_before_its_first_prompt_only() {
        let (session, mut seen) = open_as("other", json!({})).await;
        let new = sent(&mut seen, "session/new");
        assert!(new[0].get("_meta").is_none(), "{}", new[0]);
        // No HTTP MCP without `mcpCapabilities.http`.
        assert_eq!(new[0]["mcpServers"], json!([]));
        let log = Arc::new(MemoryLog::default());
        run_turn(&session, &io(log.clone(), never()), message("hi")).await;
        run_turn(&session, &io(log.clone(), never()), message("again")).await;
        let prompts = sent(&mut seen, "session/prompt");
        assert_eq!(prompts[0]["prompt"][0]["text"], "Use doc_run.");
        assert_eq!(prompts[0]["prompt"][1]["text"], "hi");
        assert_eq!(prompts[1]["prompt"][0]["text"], "again");
        assert_eq!(prompts[1]["prompt"].as_array().map(Vec::len), Some(1));
    }

    fn io(log: Arc<MemoryLog>, ask: Ask) -> TurnIo {
        TurnIo {
            log,
            key: "agent-session:1".into(),
            live: Arc::new(|_: Live| {}),
            revision: Arc::default(),
            provider: "fake".into(),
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

    /// Checks the logged events against the session events contract.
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

    fn kinds(log: &MemoryLog) -> Vec<&'static str> {
        log.read("agent-session:1")
            .unwrap_or_default()
            .iter()
            .map(|event| event.body.kind())
            .collect()
    }

    fn never() -> Ask {
        Arc::new(|_: &str| oneshot::channel().1)
    }

    #[tokio::test]
    async fn text_tools_and_text_become_two_steps() {
        let (session, _seen) = open(vec![
            chunk("Looking"),
            update(json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Read a.md", "kind": "read", "status": "pending", "rawInput": { "path": "a.md" } })),
            update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
                "content": [{ "type": "content", "content": { "type": "text", "text": "# A" } }] })),
            chunk("Done."),
        ])
        .await;
        assert_eq!(session.model, "m1");
        let log = Arc::new(MemoryLog::default());
        let (reason, reply) =
            run_turn(&session, &io(log.clone(), never()), message("read a")).await;
        assert_eq!(reason, TurnEndReason::Completed);
        assert_eq!(reply, "LookingDone.");
        check_contract(&log);
        assert_eq!(
            kinds(&log),
            vec![
                "agent/inbox/spliced",
                "turn/start",
                "agent/inbox/spliced",
                "step/start",
                "user/message",
                "assistant/message",
                "tool/call",
                "tool/result",
                "step/end",
                "step/start",
                "assistant/message",
                "step/end",
                "turn/end",
            ]
        );
        let events = log.read("agent-session:1").unwrap_or_default();
        let result = events.iter().find_map(|event| match &event.body {
            EventBody::ToolResult { name, value, .. } => Some((name.clone(), value.clone())),
            _ => None,
        });
        assert_eq!(
            result,
            Some((
                "agent_read".into(),
                json!({ "name": "agent_read", "summary": "Read a.md", "output": "# A" })
            ))
        );
    }

    #[tokio::test]
    async fn a_permission_request_waits_for_the_user_and_answers_the_agent() {
        let (session, mut seen) = open(vec![
            json!({ "jsonrpc": "2.0", "id": "p1", "method": "session/request_permission", "params": {
                "sessionId": "s1",
                "toolCall": { "toolCallId": "t1", "title": "rm -rf build", "kind": "execute" },
                "options": [
                    { "optionId": "yes", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "no", "name": "Reject", "kind": "reject_once" },
                ],
            }}),
            json!("wait"),
            chunk("ok"),
        ])
        .await;
        let log = Arc::new(MemoryLog::default());
        let ask: Ask = Arc::new(|call_id: &str| {
            assert_eq!(call_id, "t1");
            let (tx, rx) = oneshot::channel();
            let _ = tx.send("no".to_owned());
            rx
        });
        let (reason, _) = run_turn(&session, &io(log.clone(), ask), message("clean")).await;
        assert_eq!(reason, TurnEndReason::Completed);
        check_contract(&log);
        let events = log.read("agent-session:1").unwrap_or_default();
        let asked = events.iter().find_map(|event| match &event.body {
            EventBody::ApprovalAsked {
                options, reason, ..
            } => Some((options.len(), reason.clone())),
            _ => None,
        });
        assert_eq!(asked, Some((2, "rm -rf build".into())));
        assert!(events.iter().any(|event| matches!(
            event.body,
            EventBody::ApprovalDecided {
                outcome: ApprovalOutcome::Rejected,
                ..
            }
        )));
        let mut answer = None;
        while let Ok(message) = seen.try_recv() {
            if message["id"] == "p1" {
                answer = Some(message["result"].clone());
            }
        }
        assert_eq!(
            answer,
            Some(json!({ "outcome": { "outcome": "selected", "optionId": "no" } }))
        );
    }

    #[tokio::test]
    async fn images_go_out_as_image_blocks() {
        let (session, _seen) = open(Vec::new()).await;
        let blocks = session.prompt_blocks(&[
            ContentBlock::text("look"),
            ContentBlock::Image {
                url: "data:image/png;base64,AAAA".into(),
            },
            ContentBlock::Image {
                url: "/workspace-files/a.png".into(),
            },
        ]);
        assert_eq!(
            blocks,
            vec![
                json!({ "type": "text", "text": "look" }),
                json!({ "type": "image", "mimeType": "image/png", "data": "AAAA" }),
            ]
        );
    }

    #[test]
    fn stop_reasons_end_the_turn() {
        assert_eq!(end_reason("end_turn").0, TurnEndReason::Completed);
        assert_eq!(end_reason("max_tokens").0, TurnEndReason::Completed);
        assert_eq!(end_reason("cancelled").0, TurnEndReason::Cancelled);
        assert_eq!(end_reason("refusal").0, TurnEndReason::Failed);
    }

    #[tokio::test]
    async fn what_comes_after_a_turn_is_not_the_next_one_s() {
        let (session, mut seen) = open(vec![
            chunk("Reply."),
            json!({ "after": chunk("Late.") }),
            json!({ "after": { "jsonrpc": "2.0", "id": "p9", "method": "session/request_permission", "params": {
                "sessionId": "s1", "toolCall": { "toolCallId": "t9", "title": "rm" }, "options": [],
            }}}),
        ])
        .await;
        let log = Arc::new(MemoryLog::default());
        run_turn(&session, &io(log.clone(), never()), message("one")).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let ask: Ask = Arc::new(|call_id: &str| panic!("asked about {call_id}"));
        let (_, reply) = run_turn(&session, &io(log.clone(), ask), message("two")).await;
        assert_eq!(reply, "Reply.");
        let answer = std::iter::from_fn(|| seen.try_recv().ok()).find(|sent| sent["id"] == "p9");
        assert!(answer.is_some_and(|answer| answer["error"].is_object()));
    }
}
