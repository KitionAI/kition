//! One ACP agent session and its turns. The agent's `session/update`
//! notifications become the session log Kition Agent writes: text streams
//! as assistant-stream frames and settles as `assistant/message`, tool
//! calls as `tool/call` and `tool/result`, plans as `todo/write`, and
//! permission requests as `approval/asked` and `approval/decided`. A new
//! step starts whenever the agent writes text after a tool call.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use kition_core::now_millis;
use kition_harness::cancel::Cancel;
use kition_harness::driver::{
    AssistantStreamFrame, Live, LiveSink, StreamOutcome, append_live, next_turn, open_turn,
};
use kition_harness::events::{
    ApprovalOption, ApprovalOutcome, ContentBlock, EventBody, QueuedMessage, SessionEvent,
    TodoItem, TodoStatus, TurnEndReason,
};
use kition_harness::llm::StreamChunk;
use kition_harness::log::SessionLog;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use super::rpc::{AUTH_REQUIRED, Connection, Incoming, RpcError};

/// The ACP version Kition speaks.
pub const PROTOCOL_VERSION: i64 = 1;
/// How long a permission request waits for the user before it is rejected.
const APPROVAL_WAIT: Duration = Duration::from_secs(600);
/// How long a stopped turn waits for the agent to end its prompt.
const CANCEL_WAIT: Duration = Duration::from_secs(15);
const METHOD_NOT_FOUND: i64 = -32601;

/// A live agent process with one ACP session open.
pub struct AcpSession {
    conn: Arc<Connection>,
    incoming: tokio::sync::Mutex<mpsc::UnboundedReceiver<Incoming>>,
    /// The ACP session id, saved on the Kition session to resume it.
    pub id: String,
    /// The model the agent reported, logged on each reply.
    pub model: String,
    image_prompts: bool,
}

/// Where and how a session opens.
pub struct OpenOptions<'a> {
    pub name: &'a str,
    pub sign_in: &'a str,
    pub cwd: &'a Path,
    /// ACP `McpServer` entries: Kition's own tools.
    pub mcp_servers: Value,
    /// A session id from an earlier process, loaded when the agent can.
    pub resume: Option<&'a str>,
}

fn friendly(error: RpcError, options: &OpenOptions<'_>) -> String {
    if error.code == AUTH_REQUIRED || error.message.to_lowercase().contains("auth") {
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
        let mut incoming = incoming;
        let loaded = match options.resume {
            Some(id) if capabilities["loadSession"].as_bool().unwrap_or(false) => {
                let loaded = conn
                    .request(
                        "session/load",
                        json!({ "sessionId": id, "cwd": cwd, "mcpServers": options.mcp_servers }),
                    )
                    .await;
                // The agent replays the conversation as updates; the log
                // already has it.
                while incoming.try_recv().is_ok() {}
                loaded.ok().map(|result| (id.to_owned(), result))
            }
            _ => None,
        };
        let (id, result) = match loaded {
            Some(loaded) => loaded,
            None => {
                let result = conn
                    .request(
                        "session/new",
                        json!({ "cwd": cwd, "mcpServers": options.mcp_servers }),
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
            model: result["models"]["currentModelId"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            image_prompts,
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

/// Registers a wait for the user's answer to the permission request of a
/// tool call.
pub type Ask = Arc<dyn Fn(&str) -> oneshot::Receiver<String> + Send + Sync>;

/// What one turn writes to and reads from.
pub struct TurnIo {
    pub log: Arc<dyn SessionLog>,
    /// The session's log key.
    pub key: String,
    pub live: LiveSink,
    pub revision: Arc<AtomicU64>,
    /// The agent id, logged as the provider of each reply.
    pub provider: String,
    pub cancel: Cancel,
    /// Registers a wait for the user's answer to a permission request.
    pub ask: Ask,
}

/// A tool call as the agent described it so far.
#[derive(Default)]
struct ToolState {
    name: String,
    title: String,
    input: Value,
    content: Vec<String>,
    output: Value,
    settled: bool,
}

/// The state of one turn while it runs.
struct Turn<'a> {
    io: &'a TurnIo,
    model: String,
    turn: u32,
    step: u32,
    /// The text of this step, and the attempt that streams it.
    text: String,
    attempt: Option<(String, u64)>,
    /// Whether this step's `assistant/message` is in the log.
    committed: bool,
    tools: HashMap<String, ToolState>,
    /// Every text the agent wrote this turn, for the session title.
    reply: String,
}

impl<'a> Turn<'a> {
    fn append(&self, body: EventBody) -> Result<SessionEvent, String> {
        append_live(self.io.log.as_ref(), &self.io.key, &self.io.live, body)
    }

    fn frame(&self, frame: AssistantStreamFrame) {
        (self.io.live)(Live::AssistantStream(frame));
    }

    fn next_revision(&self) -> u64 {
        self.io.revision.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn attempt_id(&self) -> String {
        format!("{}#{}.{}", self.io.key, self.turn, self.step)
    }

    fn start_step(&mut self) -> Result<(), String> {
        self.append(EventBody::StepStart {
            turn: self.turn,
            step: self.step,
        })?;
        self.text.clear();
        self.committed = false;
        self.attempt = None;
        Ok(())
    }

    /// Streams `text` into this step, opening a new step when this one
    /// already handed off to tools.
    fn text(&mut self, text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        if self.committed {
            self.append(EventBody::StepEnd {
                turn: self.turn,
                step: self.step,
            })?;
            self.step += 1;
            self.start_step()?;
        }
        if self.attempt.is_none() {
            let id = self.attempt_id();
            self.frame(AssistantStreamFrame::Start {
                attempt_id: id.clone(),
                revision: self.next_revision(),
                turn: self.turn,
                step: self.step,
            });
            self.attempt = Some((id, 0));
        }
        if let Some((id, index)) = &mut self.attempt {
            let frame = AssistantStreamFrame::Chunk {
                attempt_id: id.clone(),
                revision: self.io.revision.fetch_add(1, Ordering::SeqCst) + 1,
                index: *index,
                time: now_millis(),
                chunk: StreamChunk::TextDelta {
                    index: 0,
                    text: text.to_owned(),
                },
            };
            *index += 1;
            (self.io.live)(Live::AssistantStream(frame));
        }
        self.text.push_str(text);
        self.reply.push_str(text);
        Ok(())
    }

    /// Logs this step's `assistant/message`, once.
    fn commit(&mut self, stop_reason: &str) -> Result<(), String> {
        if self.committed {
            return Ok(());
        }
        self.committed = true;
        let content = std::mem::take(&mut self.text);
        let appended = self.append(EventBody::AssistantMessage {
            turn: self.turn,
            step: self.step,
            content,
            tool_calls: Vec::new(),
            stop_reason: stop_reason.to_owned(),
            provider: self.io.provider.clone(),
            model: self.model.clone(),
            raw_items: Vec::new(),
            usage: None,
        });
        if let Some((id, index)) = self.attempt.take() {
            let outcome = match &appended {
                Ok(event) => StreamOutcome::Committed {
                    event_type: event.body.kind().to_owned(),
                    seq: event.seq,
                },
                Err(_) => StreamOutcome::Abandoned,
            };
            self.frame(AssistantStreamFrame::End {
                attempt_id: id,
                revision: self.next_revision(),
                index,
                outcome,
            });
        }
        appended.map(|_| ())
    }

    fn tool_call(&mut self, update: &Value) -> Result<(), String> {
        let call_id = update["toolCallId"].as_str().unwrap_or_default().to_owned();
        if call_id.is_empty() {
            return Ok(());
        }
        if !self.tools.contains_key(&call_id) {
            self.commit("tool_use")?;
            let mut state = ToolState::default();
            merge(&mut state, update);
            self.append(EventBody::ToolCall {
                turn: self.turn,
                step: self.step,
                call_id: call_id.clone(),
                name: state.name.clone(),
                arguments: json!({ "title": state.title, "input": state.input }),
                hosted: false,
            })?;
            self.tools.insert(call_id.clone(), state);
        } else if let Some(state) = self.tools.get_mut(&call_id) {
            merge(state, update);
        }
        self.settle_tool(&call_id, update["status"].as_str().unwrap_or_default())
    }

    fn settle_tool(&mut self, call_id: &str, status: &str) -> Result<(), String> {
        let failed = status == "failed";
        if !(failed || status == "completed") {
            return Ok(());
        }
        let Some(state) = self.tools.get_mut(call_id) else {
            return Ok(());
        };
        if state.settled {
            return Ok(());
        }
        state.settled = true;
        let text = state.content.join("\n");
        let output = if state.output.is_null() {
            json!(text)
        } else {
            state.output.clone()
        };
        let body = EventBody::ToolResult {
            turn: self.turn,
            step: self.step,
            call_id: call_id.to_owned(),
            name: state.name.clone(),
            value: if failed {
                Value::Null
            } else {
                json!({ "name": state.name, "summary": state.title, "output": output })
            },
            content: vec![ContentBlock::text(text)],
            is_error: failed,
            meta: Some(
                json!({ "kind": "agent.tool", "agent": self.io.provider, "title": state.title }),
            ),
            hosted: false,
        };
        self.append(body).map(|_| ())
    }

    fn plan(&self, update: &Value) -> Result<(), String> {
        let todos = update["entries"]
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
            .unwrap_or_default();
        self.append(EventBody::TodoWrite { todos }).map(|_| ())
    }

    fn update(&mut self, params: &Value) -> Result<(), String> {
        let update = &params["update"];
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => {
                if update["content"]["type"] == "text" {
                    let text = update["content"]["text"].as_str().unwrap_or_default();
                    self.text(text)?;
                }
                Ok(())
            }
            "tool_call" | "tool_call_update" => self.tool_call(update),
            "plan" => self.plan(update),
            _ => Ok(()),
        }
    }

    /// Asks the user about one permission request and answers the agent.
    async fn permission(&mut self, session: &AcpSession, id: Value, params: &Value) {
        let call = &params["toolCall"];
        let call_id = call["toolCallId"].as_str().unwrap_or_default().to_owned();
        if !self.tools.contains_key(&call_id) && !call_id.is_empty() {
            let _ = self.tool_call(call);
        }
        let state = self.tools.get(&call_id);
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
        let approval = format!("approval:{call_id}");
        let asked = self.append(EventBody::ApprovalAsked {
            id: approval.clone(),
            tool_name: state.map(|state| state.name.clone()).unwrap_or_default(),
            call_id: call_id.clone(),
            reason: state.map(|state| state.title.clone()).unwrap_or_default(),
            options: options.clone(),
        });
        let answer = if asked.is_err() || self.io.cancel.is_cancelled() {
            None
        } else {
            let waiting = (self.io.ask)(&call_id);
            tokio::select! {
                answer = waiting => answer.ok(),
                () = self.io.cancel.cancelled() => None,
                () = tokio::time::sleep(APPROVAL_WAIT) => {
                    options.iter().find(|option| option.kind.starts_with("reject")).map(|option| option.id.clone())
                }
            }
        };
        let chosen = answer.and_then(|answer| options.iter().find(|option| option.id == answer));
        let (result, outcome) = match chosen {
            Some(option) => (
                json!({ "outcome": { "outcome": "selected", "optionId": option.id } }),
                if option.kind.starts_with("allow") {
                    ApprovalOutcome::AllowedOnce
                } else {
                    ApprovalOutcome::Rejected
                },
            ),
            None => (
                json!({ "outcome": { "outcome": "cancelled" } }),
                ApprovalOutcome::Cancelled,
            ),
        };
        let _ = self.append(EventBody::ApprovalDecided {
            id: approval,
            outcome,
        });
        session.conn.respond(id, Ok(result)).await;
    }

    async fn incoming(&mut self, session: &AcpSession, message: Incoming) -> Result<(), String> {
        match message {
            Incoming::Notification { method, params } if method == "session/update" => {
                if params["sessionId"].as_str() == Some(session.id.as_str()) {
                    self.update(&params)?;
                }
                Ok(())
            }
            Incoming::Notification { .. } => Ok(()),
            Incoming::Request { id, method, params } => {
                if method == "session/request_permission" {
                    self.permission(session, id, &params).await;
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
                Some("terminal") => None,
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
    let events = io.log.read(&io.key).unwrap_or_default();
    let mut turn = Turn {
        io,
        model: session.model.clone(),
        turn: next_turn(&events),
        step: 1,
        text: String::new(),
        attempt: None,
        committed: false,
        tools: HashMap::new(),
        reply: String::new(),
    };
    (io.live)(Live::Status { running: true });
    let outcome = drive(session, &mut turn, message).await;
    let (reason, error) = match outcome {
        Ok(stop) => end_reason(&stop),
        Err(error) => (TurnEndReason::Failed, error),
    };
    let _ = turn.append(EventBody::TurnEnd {
        turn: turn.turn,
        reason,
        error,
    });
    (io.live)(Live::Status { running: false });
    (reason, turn.reply)
}

async fn drive(
    session: &AcpSession,
    turn: &mut Turn<'_>,
    message: QueuedMessage,
) -> Result<String, String> {
    let prompt = session.prompt_blocks(&message.content);
    open_turn(
        turn.io.log.as_ref(),
        &turn.io.key,
        &turn.io.live,
        turn.turn,
        Some(&message),
    )?;
    turn.start_step()?;
    turn.append(EventBody::UserMessage {
        id: message.id.clone(),
        content: message.content,
        source: message.source,
    })?;
    let mut incoming = session.incoming.lock().await;
    let request = session.conn.request(
        "session/prompt",
        json!({ "sessionId": session.id, "prompt": prompt }),
    );
    tokio::pin!(request);
    let mut cancel_sent = false;
    let deadline = tokio::time::sleep(Duration::MAX / 4);
    tokio::pin!(deadline);
    let result = loop {
        tokio::select! {
            biased;
            message = incoming.recv() => match message {
                Some(message) => turn.incoming(session, message).await?,
                None => break Err(RpcError { code: -32099, message: "the agent stopped".into() }),
            },
            result = &mut request => break result,
            () = turn.io.cancel.cancelled(), if !cancel_sent => {
                cancel_sent = true;
                let _ = session.conn.notify("session/cancel", json!({ "sessionId": session.id })).await;
                deadline.as_mut().reset(tokio::time::Instant::now() + CANCEL_WAIT);
            },
            () = &mut deadline => {
                break Ok(json!({ "stopReason": "cancelled" }));
            },
        }
    };
    // Updates sent before the response are already queued.
    while let Ok(message) = incoming.try_recv() {
        turn.incoming(session, message).await?;
    }
    drop(incoming);
    let stop = match result {
        Ok(result) => result["stopReason"]
            .as_str()
            .unwrap_or("end_turn")
            .to_owned(),
        Err(_) if turn.io.cancel.is_cancelled() => "cancelled".to_owned(),
        Err(error) => {
            let _ = turn.commit("error");
            let _ = turn.append(EventBody::StepEnd {
                turn: turn.turn,
                step: turn.step,
            });
            return Err(error.message);
        }
    };
    turn.commit(&stop)?;
    turn.append(EventBody::StepEnd {
        turn: turn.turn,
        step: turn.step,
    })?;
    Ok(stop)
}

#[cfg(test)]
mod tests {
    use kition_harness::events::MessageSource;
    use kition_harness::log::MemoryLog;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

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
                            "agentCapabilities": { "loadSession": false, "promptCapabilities": { "image": true } },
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
                        for step in &script {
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
                name: "Fake",
                sign_in: "fake login",
                cwd: Path::new("/tmp"),
                mcp_servers: json!([]),
                resume: None,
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
}
