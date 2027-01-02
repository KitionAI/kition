//! The terminal of a session whose agent runs in one (Claude Code, Codex
//! in its command line): `GET .../terminal` streams its output as NDJSON
//! (`{"seq", "data"}` with base64 bytes, then `{"exited"}`), starting it on
//! first use; `POST .../terminal/input`, `/resize` and `/restart` drive it
//! (`contracts/runtime/agent-terminal.schema.json`).
//!
//! Claude Code says which conversation it is in ([`conversation`], and the
//! context server's `terminal::NOTE_CONVERSATION`), and the next start goes
//! on with that one, after its exit and after Kition was quit.
//!
//! The agent reaches the kit tools at `POST .../mcp/kits`, the session's own
//! route ([`kits_mcp`]), as an agent of its own: each kit write it asks for
//! is logged in the session's log as `tool/call` when it starts and
//! `tool/result` with the kit's receipt (or error) when it ends, inside a
//! turn opened at the first write and ended when the terminal exits, after
//! the writes under way. So the window reads what the session changed as it
//! reads a chat turn's changes.

use std::path::PathBuf;
use std::sync::{Arc, PoisonError, Weak};

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use kition_core::{AppError, AppResult};
use kition_harness::driver::next_turn;
use kition_harness::events::{ContentBlock, EventBody, SessionEvent, TurnEndReason};
use kition_harness::log::{SessionLog, SqliteLog};
use kition_http::{CurrentUser, JsonBody, ok};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::external::terminal::{self, Launch, Terminal};
use crate::external::{AgentSpec, Protocol, TerminalTurn, locate, spec};
use crate::log::log_key;
use crate::prompts;
use crate::routes::AgentState;
use crate::run::Agent;
use crate::session::owned_session;
use crate::store::{self, AgentSession};
use crate::stream::Emitter;

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Size {
    cols: u16,
    rows: u16,
}

impl Default for Size {
    fn default() -> Self {
        Self {
            cols: 100,
            rows: 30,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct StreamQuery {
    after: u64,
    cols: Option<u16>,
    rows: Option<u16>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Input {
    /// What the user typed or pasted, as text.
    data: String,
}

fn parse_id(raw: &str) -> AppResult<i64> {
    raw.trim()
        .parse()
        .map_err(|_| AppError::bad_request("Invalid session ID"))
}

/// The caller's session and its terminal agent's spec.
async fn terminal_session(
    state: &AgentState,
    raw: &str,
    user: &CurrentUser,
) -> AppResult<(AgentSession, &'static AgentSpec)> {
    let session = owned_session(&state.agent, parse_id(raw)?, user.id).await?;
    let spec = spec(&session.agent)
        .filter(|spec| spec.protocol == Protocol::Terminal)
        .ok_or_else(|| AppError::bad_request("This session's agent does not run in a terminal."))?;
    Ok((session, spec))
}

/// The version of the session's agent, where its start asks for one.
async fn version(agent: &Agent, spec: &AgentSpec) -> Option<terminal::Version> {
    if spec.id != "claude" {
        return None;
    }
    crate::external::version(&agent.external().find(spec.program)?).await
}

/// Starts the session's agent, of the version `version`, in a new terminal.
fn start(
    agent: &Agent,
    session: &AgentSession,
    spec: &AgentSpec,
    version: Option<terminal::Version>,
    size: &Size,
) -> AppResult<Arc<Terminal>> {
    let program = agent.external().find(spec.program).ok_or_else(|| {
        AppError::bad_request(format!(
            "{} is not installed on this computer. Install it from {}, then try again.",
            spec.name, spec.install_url
        ))
    })?;
    let mut env = locate::agent_env();
    let mcp = agent.mcp_access(session.id);
    // The kit tools on the session's own route, which logs the agent's writes.
    let claude_config = match (spec.id, &mcp, agent.external().dir()) {
        ("claude", Some(mcp), Some(dir)) => Some(
            terminal::claude_mcp_config(
                dir,
                session.id,
                &mcp.kits_url,
                Some(&mcp.context_url),
                &mcp.token,
            )
            .map_err(AppError::internal)?,
        ),
        _ => None,
    };
    if let Some(mcp) = &mcp {
        env.push(("KITION_MCP_TOKEN".into(), mcp.token.clone()));
    }
    let mut args = Vec::new();
    let mut missing = false;
    if spec.id == "claude" {
        let (config_dir, home) = claude_places(agent);
        let mut start = terminal::claude_start(
            terminal::claude_folder(config_dir.as_deref(), home.as_deref()).as_deref(),
            &session.agent_session_id,
            &session.chat_id,
        );
        // Claude Code knows better which records it has: a chat never stays where it cannot start.
        let last = agent.external().terminal(session.id);
        if let (Some(last), Some(id)) = (last, start.args.last())
            && last.refused(id)
        {
            start = terminal::ClaudeStart::anew();
        }
        let theme = terminal::claude_theme(config_dir.as_deref(), home.as_deref());
        let hooks = mcp
            .as_ref()
            .filter(|_| claude_config.is_some())
            .map(|mcp| terminal::claude_hooks(version, &mcp.conversation_url, start.resumes()))
            .unwrap_or_default();
        args.extend(terminal::claude_settings(theme.as_deref(), hooks));
        args.extend(start.args);
        missing = start.missing;
    }
    // The instructions are last: they have lines, and a Windows command file gets nothing after the first.
    args.extend(terminal::args(
        spec.id,
        mcp.as_ref().map(|mcp| mcp.kits_url.as_str()),
        mcp.as_ref().map(|mcp| mcp.context_url.as_str()),
        claude_config.as_deref(),
        &crate::external::guide::instructions(
            &crate::external::guide::kit_files(agent.kits()),
            crate::external::guide::Channel::Terminal,
        ),
    ));
    let cwd = agent.workspace().root().to_path_buf();
    let terminal = Terminal::start(Launch {
        program: &program,
        args,
        cwd: &cwd,
        env,
        cols: size.cols,
        rows: size.rows,
    })
    .map_err(AppError::internal)?;
    if missing {
        terminal.note_conversation_missing();
    }
    agent.external().set_terminal(session.id, terminal.clone());
    end_turn_on_exit(agent.clone(), session.id, &terminal);
    Ok(terminal)
}

/// Where Claude Code's files may be: `CLAUDE_CONFIG_DIR`, and the person's home folder, which Windows
/// has in `USERPROFILE` also where a shell sets `HOME`.
fn claude_places(agent: &Agent) -> (Option<PathBuf>, Option<PathBuf>) {
    let folder = |name| agent.external().folder(name);
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    (folder("CLAUDE_CONFIG_DIR"), folder(home))
}

/// What Claude Code says of the conversation it is in: what its hooks get
/// (`terminal::claude_hooks`), of which only this is read.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Said {
    session_id: String,
    /// What the person asked; empty at the end of a turn and when they change the conversation.
    prompt: String,
}

/// `POST .../terminal/conversation`: Claude Code says which conversation it is
/// in, with every message and at the end of every turn. The answer is empty:
/// Claude Code would show the person anything else as an error.
pub async fn conversation(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(said): JsonBody<Said>,
) -> AppResult<Response> {
    let (session, _) = terminal_session(&state, &id, &user).await?;
    note_conversation(&state.agent, &session, &said).await?;
    Ok(axum::http::StatusCode::NO_CONTENT.into_response())
}

/// Keeps the conversation the session's Claude Code said it is in: the chat
/// goes on with it at the next start, and is called what Claude Code calls it.
pub(crate) async fn note_conversation(
    agent: &Agent,
    session: &AgentSession,
    said: &Said,
) -> AppResult<()> {
    if session.agent != "claude" {
        return Err(AppError::bad_request(
            "This session's agent does not say its conversation.",
        ));
    }
    let conversation = uuid::Uuid::parse_str(said.session_id.trim())
        .map_err(|_| AppError::bad_request("Invalid conversation ID"))?;
    let places = claude_places(agent);
    let name = tokio::task::spawn_blocking(move || {
        let (config_dir, home) = places;
        terminal::claude_folder(config_dir.as_deref(), home.as_deref())
            .and_then(|folder| terminal::claude_record(&folder, conversation))
            .map(|record| terminal::claude_title(&record))
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    let conversation = store::Conversation {
        id: conversation.to_string(),
        name,
        asked: prompts::title_from_asked(&said.prompt),
    };
    let session_id = session.id;
    agent
        .with_db(move |conn| store::save_conversation(conn, session_id, &conversation))
        .await
}

/// Ends the session's open turn once `terminal` exits, unless another
/// terminal of the session opened it. The kit writes its agent has under
/// way are logged first; the exit is published once the turn ended
/// ([`Terminal::settle`]).
fn end_turn_on_exit(agent: Agent, session_id: i64, terminal: &Arc<Terminal>) {
    let ended = Arc::downgrade(terminal);
    let mut state = terminal.watch();
    tokio::spawn(async move {
        let _ = state.wait_for(|state| state.exited.is_some()).await;
        let Some(terminal) = ended.upgrade() else {
            return;
        };
        let drained = terminal.writes().write().await;
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(error) = end_turn(&agent, session_id, &ended) {
                tracing::warn!(session_id, %error, "could not end the terminal's turn");
            }
        })
        .await;
        drop(drained);
        terminal.settle();
    });
}

/// Appends the end of the turn `terminal` opened in the session's log.
pub(crate) fn end_turn(
    agent: &Agent,
    session_id: i64,
    terminal: &Weak<Terminal>,
) -> Result<(), String> {
    let mut turns = agent
        .external()
        .terminal_turns()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let Some(open) = turns.get(&session_id) else {
        return Ok(());
    };
    if !Weak::ptr_eq(&open.terminal, terminal) {
        return Ok(());
    }
    let turn = open.turn;
    turns.remove(&session_id);
    close_turn(
        &SqliteLog::new(agent.db().clone()),
        &log_key(session_id),
        turn,
        TurnEndReason::Completed,
    )
}

fn close_turn(
    log: &dyn SessionLog,
    key: &str,
    turn: u32,
    reason: TurnEndReason,
) -> Result<(), String> {
    log.append(key, EventBody::StepEnd { turn, step: 1 })?;
    log.append(
        key,
        EventBody::TurnEnd {
            turn,
            reason,
            error: String::new(),
        },
    )?;
    Ok(())
}

/// The last turn in `events` without its `turn/end`.
fn unended_turn(events: &[SessionEvent]) -> Option<u32> {
    let mut open = None;
    for event in events {
        match event.body {
            EventBody::TurnStart { turn } => open = Some(turn),
            EventBody::TurnEnd { turn, .. } if open == Some(turn) => open = None,
            _ => {}
        }
    }
    open
}

/// The MCP identity of session `session_id`'s agent: the same for every
/// message of the session, and another for each session, so the kits'
/// journal tells two terminals' writes apart (an undo never takes back
/// another session's edit).
fn mcp_session(session_id: i64) -> kition_kits::mcp::Session {
    kition_kits::mcp::Session::for_connection(&format!("kition-agent-session-{session_id}"))
}

/// A call of a kit tool that changes files: the tool and its arguments.
struct KitCall {
    name: String,
    arguments: Value,
}

/// The kit write `message` asks for, when it calls a kit tool that changes
/// files; `None` for anything else.
fn kit_call(kits: &kition_kits::KitManager, message: &Value) -> Option<KitCall> {
    if message.get("method").and_then(Value::as_str) != Some("tools/call") {
        return None;
    }
    let name = message.pointer("/params/name").and_then(Value::as_str)?;
    if !kition_kits::tools::offered(kits)
        .iter()
        .any(|spec| spec.name == name && spec.writes)
    {
        return None;
    }
    Some(KitCall {
        name: name.to_owned(),
        arguments: message
            .pointer("/params/arguments")
            .cloned()
            .unwrap_or_else(|| json!({})),
    })
}

/// The kit's answer to a write: whether it was refused or failed, its
/// summary (the first text without the JSON line after it), its receipt,
/// and its texts.
struct KitAnswer {
    is_error: bool,
    summary: String,
    output: Value,
    content: Vec<ContentBlock>,
}

fn kit_answer(answer: Option<&Value>) -> KitAnswer {
    let result = answer.and_then(|answer| answer.get("result"));
    let texts: Vec<&str> = result
        .and_then(|result| result.get("content"))
        .and_then(Value::as_array)
        .map(|content| {
            content
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    let first = texts.first().copied().unwrap_or_default();
    let summary = first
        .rsplit_once('\n')
        .map_or(first, |(summary, _)| summary);
    KitAnswer {
        is_error: result
            .and_then(|result| result.get("isError"))
            .and_then(Value::as_bool)
            != Some(false),
        summary: summary.to_owned(),
        output: result
            .and_then(|result| result.get("structuredContent"))
            .cloned()
            .unwrap_or(Value::Null),
        content: texts.into_iter().map(ContentBlock::text).collect(),
    }
}

/// Logs the start of `call` in the session's open turn, opening one when
/// `terminal` has none (and ending a turn the app left open when it quit);
/// the turn and the call's id.
fn log_kit_call(
    agent: &Agent,
    session_id: i64,
    terminal: &Weak<Terminal>,
    call: &KitCall,
) -> Result<(u32, String), String> {
    let log = SqliteLog::new(agent.db().clone());
    let key = log_key(session_id);
    let mut turns = agent
        .external()
        .terminal_turns()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let open = turns
        .get(&session_id)
        .filter(|open| Weak::ptr_eq(&open.terminal, terminal))
        .map(|open| open.turn);
    let turn = match open {
        Some(turn) => turn,
        None => {
            let events = log.read_kinds(&key, &["turn/start", "turn/end"])?;
            if let Some(unended) = unended_turn(&events) {
                // The turn of a terminal that was restarted, or that ran when the app quit.
                let reason = if turns.contains_key(&session_id) {
                    TurnEndReason::Completed
                } else {
                    TurnEndReason::Cancelled
                };
                close_turn(&log, &key, unended, reason)?;
            }
            let turn = next_turn(&events);
            log.append(&key, EventBody::TurnStart { turn })?;
            log.append(&key, EventBody::StepStart { turn, step: 1 })?;
            turns.insert(
                session_id,
                TerminalTurn {
                    turn,
                    terminal: terminal.clone(),
                },
            );
            turn
        }
    };
    let call_id = format!("kit-{}", uuid::Uuid::new_v4().simple());
    log.append(
        &key,
        EventBody::ToolCall {
            turn,
            step: 1,
            call_id: call_id.clone(),
            name: call.name.clone(),
            arguments: call.arguments.clone(),
            hosted: false,
        },
    )?;
    Ok((turn, call_id))
}

/// Logs the kit's answer to the call `call_id` of turn `turn`: the receipt
/// of a completed write, the error of a refused or failed one.
fn log_kit_result(
    agent: &Agent,
    session_id: i64,
    turn: u32,
    call_id: String,
    name: String,
    answer: KitAnswer,
) -> Result<(), String> {
    let value = if answer.is_error {
        Value::Null
    } else {
        json!({ "name": name, "summary": answer.summary, "output": answer.output })
    };
    SqliteLog::new(agent.db().clone()).append(
        &log_key(session_id),
        EventBody::ToolResult {
            turn,
            step: 1,
            call_id,
            value,
            name,
            content: answer.content,
            is_error: answer.is_error,
            meta: None,
            hosted: false,
        },
    )?;
    Ok(())
}

/// Runs `work` on the blocking pool; a failure is logged as `what`.
async fn blocking<T: Send + 'static>(
    session_id: i64,
    what: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Option<T> {
    match tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())
        .and_then(|done| done)
    {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!(session_id, %error, "{what}");
            None
        }
    }
}

/// `POST .../mcp/kits`: the kit tools for the session's terminal agent, as
/// `POST /mcp/kits` serves them (`kition-kits-http`), as the session's own
/// agent ([`mcp_session`]). Each kit write is logged in the session's log:
/// its `tool/call` before it runs, in the turn of the terminal running then,
/// and its `tool/result` (the kit's receipt, or its error) once it ended.
/// The terminal's exit waits for the writes under way.
pub async fn kits_mcp(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(message): JsonBody<Value>,
) -> AppResult<Response> {
    let (session, _) = terminal_session(&state, &id, &user).await?;
    let kits = state
        .agent
        .kits()
        .ok_or_else(|| AppError::not_found("This runtime has no kits."))?;
    let call = kit_call(kits, &message);
    // The terminal that asked, taken before anything is awaited: a restart meanwhile starts another one.
    let terminal = state.agent.external().terminal(session.id);
    let _under_way = match (&call, &terminal) {
        (Some(_), Some(terminal)) => Some(terminal.writes().read().await),
        _ => None,
    };
    let logged = match call {
        Some(call) => {
            let agent = state.agent.clone();
            let asked = terminal.as_ref().map_or_else(Weak::new, Arc::downgrade);
            let name = call.name.clone();
            blocking(
                session.id,
                "could not log a terminal agent's kit write",
                move || log_kit_call(&agent, session.id, &asked, &call),
            )
            .await
            .map(|(turn, call_id)| (turn, call_id, name))
        }
        None => None,
    };
    let answer = kition_kits::mcp::handle_in(
        kits,
        &mcp_session(session.id),
        &message,
        kition_kits::tools::CallOptions::default(),
    )
    .await;
    if let Some((turn, call_id, name)) = logged {
        let agent = state.agent.clone();
        let outcome = kit_answer(answer.as_ref());
        blocking(
            session.id,
            "could not log a terminal agent's kit write",
            move || log_kit_result(&agent, session.id, turn, call_id, name, outcome),
        )
        .await;
    }
    let Some(answer) = answer else {
        return Ok(axum::http::StatusCode::ACCEPTED.into_response());
    };
    Ok((
        [(header::CONTENT_TYPE, "application/json")],
        answer.to_string(),
    )
        .into_response())
}

fn line(chunk: &terminal::Chunk) -> serde_json::Value {
    json!({ "seq": chunk.seq, "data": base64::engine::general_purpose::STANDARD.encode(&chunk.data) })
}

/// Streams the terminal's output after `after`, starting it when the
/// session has none.
pub async fn stream(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Query(query): Query<StreamQuery>,
) -> AppResult<Response> {
    let (session, spec) = terminal_session(&state, &id, &user).await?;
    let size = Size {
        cols: query.cols.unwrap_or(100),
        rows: query.rows.unwrap_or(30),
    };
    let terminal = match state.agent.external().terminal(session.id) {
        Some(terminal) => {
            terminal.resize(size.cols, size.rows);
            terminal
        }
        None => {
            let version = version(&state.agent, spec).await;
            // Another window may have started it meanwhile.
            match state.agent.external().terminal(session.id) {
                Some(terminal) => terminal,
                None => start(&state.agent, &session, spec, version, &size)?,
            }
        }
    };
    let (emitter, response) = Emitter::channel();
    tokio::spawn(follow(terminal, emitter, query.after));
    Ok(response)
}

async fn follow(terminal: Arc<Terminal>, emitter: Emitter, after: u64) {
    let mut watch = terminal.watch();
    let mut last = after;
    if terminal.conversation_missing() && !emitter.line(&json!({ "conversation": "missing" })) {
        return;
    }
    loop {
        for chunk in terminal.after(last) {
            last = chunk.seq;
            if !emitter.line(&line(&chunk)) {
                return;
            }
        }
        if let Some(code) = terminal.exited() {
            // The exit is published once the agent's writes under way are logged and its turn ended, so the
            // window reads the whole session when it hears of it.
            let mut settled = terminal.settled();
            tokio::select! {
                _ = settled.wait_for(|settled| *settled) => {}
                () = emitter.closed() => return,
            }
            // Output read before the exit is in the buffer by now.
            for chunk in terminal.after(last) {
                emitter.line(&line(&chunk));
            }
            emitter.line(&json!({ "exited": code }));
            emitter.finish();
            return;
        }
        tokio::select! {
            changed = watch.changed() => if changed.is_err() { return },
            () = emitter.closed() => return,
        }
    }
}

pub async fn input(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(input): JsonBody<Input>,
) -> AppResult<Response> {
    let (session, _) = terminal_session(&state, &id, &user).await?;
    let terminal = state
        .agent
        .external()
        .terminal(session.id)
        .ok_or_else(|| AppError::conflict("The terminal is not running."))?;
    terminal
        .input(input.data.as_bytes())
        .map_err(AppError::conflict)?;
    Ok(ok(json!({ "written": input.data.len() })))
}

pub async fn resize(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(size): JsonBody<Size>,
) -> AppResult<Response> {
    let (session, _) = terminal_session(&state, &id, &user).await?;
    if let Some(terminal) = state.agent.external().terminal(session.id) {
        terminal.resize(size.cols, size.rows);
    }
    Ok(ok(json!({ "resized": true })))
}

/// Starts the agent again in a new terminal; the old one is stopped.
pub async fn restart(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(size): JsonBody<Size>,
) -> AppResult<Response> {
    let (session, spec) = terminal_session(&state, &id, &user).await?;
    let version = version(&state.agent, spec).await;
    start(&state.agent, &session, spec, version, &size)?;
    Ok(ok(json!({ "restarted": true })))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::run::AgentConfig;
    use kition_ai::engine::Engine;
    use kition_store::Db;

    fn agent(db: &Db, dir: &std::path::Path) -> Agent {
        Agent::new(AgentConfig {
            db: db.clone(),
            engine: Engine::new(dir.to_path_buf(), None),
            workspace_dir: dir.to_path_buf(),
            upload_dir: dir.to_path_buf(),
            policy_path: None,
            mcp_path: None,
            kits: None,
            kition_mcp: None,
            agent_dir: None,
        })
    }

    /// Logs one completed kit write of the terminal `terminal` (its call, then its receipt).
    fn log_kit_write(
        agent: &Agent,
        session_id: i64,
        terminal: &Weak<Terminal>,
    ) -> Result<(), String> {
        let (turn, call_id) = log_kit_call(agent, session_id, terminal, &call())?;
        log_kit_result(
            agent,
            session_id,
            turn,
            call_id,
            "ink_run".into(),
            receipt(),
        )
    }

    fn call() -> KitCall {
        KitCall {
            name: "ink_run".into(),
            arguments: json!({ "path": "Notes.kink", "command": "text.append" }),
        }
    }

    fn receipt() -> KitAnswer {
        KitAnswer {
            is_error: false,
            summary: "Ran text.append".into(),
            output: json!({ "path": "Notes.kink", "changes": { "changed": [{ "id": "note:1", "type": "Note" }] } }),
            content: vec![ContentBlock::text("Ran text.append")],
        }
    }

    fn cat(dir: &std::path::Path) -> Arc<Terminal> {
        Terminal::start(Launch {
            program: std::path::Path::new("/bin/cat"),
            args: Vec::new(),
            cwd: dir,
            env: Vec::new(),
            cols: 80,
            rows: 24,
        })
        .unwrap_or_else(|error| panic!("{error}"))
    }

    fn types(log: &SqliteLog) -> Vec<String> {
        log.read(&log_key(1))
            .unwrap_or_default()
            .iter()
            .map(|event| match &event.body {
                EventBody::TurnStart { turn } => format!("turn/start {turn}"),
                EventBody::TurnEnd { turn, reason, .. } => format!("turn/end {turn} {reason:?}"),
                body => body.kind().to_owned(),
            })
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn terminal_kit_writes_turn_ends_at_exit_and_a_turn_left_open_ends_before_the_next() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let db = Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        let agent = agent(&db, dir.path());
        let log = SqliteLog::new(db.clone());
        let terminal = cat(dir.path());
        agent.external().set_terminal(1, terminal.clone());
        end_turn_on_exit(agent.clone(), 1, &terminal);
        let asked = Arc::downgrade(&terminal);

        log_kit_write(&agent, 1, &asked).unwrap_or_else(|error| panic!("{error}"));
        log_kit_write(&agent, 1, &asked).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            types(&log),
            [
                "turn/start 1",
                "step/start",
                "tool/call",
                "tool/result",
                "tool/call",
                "tool/result"
            ]
        );

        terminal.kill();
        for _ in 0..100 {
            if types(&log).len() > 6 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(types(&log)[6..], ["step/end", "turn/end 1 Completed"]);

        // The next write opens the next turn; the app quits while it is open.
        log_kit_write(&agent, 1, &asked).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(types(&log)[8], "turn/start 2");
        let relaunched = self::agent(&db, dir.path());
        log_kit_write(&relaunched, 1, &Weak::new()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            types(&log)[12..],
            [
                "step/end",
                "turn/end 2 Cancelled",
                "turn/start 3",
                "step/start",
                "tool/call",
                "tool/result"
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn terminal_kit_writes_the_exit_waits_for_a_write_under_way_which_stays_its_terminals() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let db = Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        let agent = agent(&db, dir.path());
        let log = SqliteLog::new(db.clone());
        let terminal = cat(dir.path());
        agent.external().set_terminal(1, terminal.clone());
        end_turn_on_exit(agent.clone(), 1, &terminal);
        let mut settled = terminal.settled();

        // A write is under way when the terminal exits and is restarted.
        let under_way = terminal.writes().read().await;
        let (turn, call_id) = log_kit_call(&agent, 1, &Arc::downgrade(&terminal), &call())
            .unwrap_or_else(|error| panic!("{error}"));
        let restarted = cat(dir.path());
        agent.external().set_terminal(1, restarted.clone());
        for _ in 0..100 {
            if terminal.exited().is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(terminal.exited().is_some());
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(!*settled.borrow(), "the exit waits for the write");
        assert_eq!(types(&log), ["turn/start 1", "step/start", "tool/call"]);

        // The write ends in its own terminal's turn, and then that turn ends and the exit is published.
        log_kit_result(&agent, 1, turn, call_id, "ink_run".into(), receipt())
            .unwrap_or_else(|error| panic!("{error}"));
        drop(under_way);
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            settled.wait_for(|settled| *settled),
        )
        .await
        .unwrap_or_else(|error| panic!("{error}"))
        .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            types(&log),
            [
                "turn/start 1",
                "step/start",
                "tool/call",
                "tool/result",
                "step/end",
                "turn/end 1 Completed"
            ]
        );
        restarted.kill();
    }

    /// A runtime over `db` whose Claude Code is a program that writes down how it was started, whose
    /// folder is `dir/claude`, and which goes on with nothing while there is a file `dir/refuses`.
    fn with_claude(db: &Db, dir: &std::path::Path) -> Agent {
        use std::os::unix::fs::PermissionsExt;
        let agent = agent(db, dir);
        let program = dir.join("claude.sh");
        let started = dir.join("started");
        let script = format!(
            "#!/bin/sh\n[ \"$1\" = --version ] && echo '2.1.354 (Claude Code)' && exit\n\
             for arg; do printf '%s ' \"$arg\" >> '{0}'; done\necho >> '{0}'\n\
             [ -e '{1}' ] && echo \"No conversation found: $4\" && exit 1\nexec cat\n",
            started.display(),
            dir.join("refuses").display(),
        );
        std::fs::write(&program, script).unwrap_or_else(|error| panic!("{error}"));
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|error| panic!("{error}"));
        agent.external().stand_in("claude", program);
        agent
            .external()
            .stand_in("CLAUDE_CONFIG_DIR", dir.join("claude"));
        agent
    }

    /// Opens the session's terminal as the window does: how its agent was started, and the first line
    /// of the stream when it is no output.
    async fn open(state: &AgentState, dir: &std::path::Path, id: i64) -> (String, Option<Value>) {
        use http_body_util::BodyExt;
        let _ = std::fs::remove_file(dir.join("started"));
        let response = stream(
            State(state.clone()),
            user(),
            Path(id.to_string()),
            Query(StreamQuery::default()),
        )
        .await
        .unwrap_or_else(|error| panic!("{error}"));
        let mut started = String::new();
        for _ in 0..100 {
            started = std::fs::read_to_string(dir.join("started")).unwrap_or_default();
            if started.ends_with('\n') {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let first = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            response.into_body().frame(),
        )
        .await
        .ok()
        .flatten()
        .and_then(Result::ok)
        .and_then(|frame| frame.into_data().ok())
        .and_then(|line| serde_json::from_slice::<Value>(&line).ok())
        .filter(|line| line.get("seq").is_none());
        (started, first)
    }

    fn user() -> CurrentUser {
        CurrentUser {
            user: kition_store::users::User { id: 1 },
        }
    }

    fn state(agent: Agent, db: &Db) -> AgentState {
        AgentState {
            auth: kition_http::AuthConfig { db: db.clone() },
            agent,
            ai_gate: Arc::new(|| true),
            workspace_id: "0123456789abcdef".into(),
        }
    }

    /// What Claude Code's hook says of the conversation `id`, with what the person asked.
    async fn say(state: &AgentState, session_id: i64, id: &str, prompt: &str) {
        let said = Said {
            session_id: id.to_owned(),
            prompt: prompt.to_owned(),
        };
        let answer = conversation(
            State(state.clone()),
            user(),
            Path(session_id.to_string()),
            JsonBody(said),
        )
        .await
        .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(answer.status(), axum::http::StatusCode::NO_CONTENT);
    }

    /// What Claude Code's hook says when the person changed to the conversation `id`.
    async fn change(state: &AgentState, session_id: i64, id: &str) -> Value {
        use http_body_util::BodyExt;
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": terminal::NOTE_CONVERSATION, "arguments": { "session_id": id },
        } });
        let answer = crate::context::mcp(
            State(state.clone()),
            user(),
            Path(session_id.to_string()),
            JsonBody(message),
        )
        .await
        .unwrap_or_else(|error| panic!("{error}"));
        let body = answer.into_body().collect().await;
        let body = body.unwrap_or_else(|error| panic!("{error}")).to_bytes();
        serde_json::from_slice(&body).unwrap_or_default()
    }

    fn row(db: &Db, id: i64) -> AgentSession {
        let conn = db.conn().unwrap_or_else(|error| panic!("{error}"));
        store::find_session(&conn, id, 1)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Kition is quit with a chat in Claude Code's terminal and started again: the history calls the
    /// chat what it is about, and opening it goes on with its conversation.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_claude_code_chat_goes_on_after_kition_was_quit() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let db = Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        let id = {
            let conn = db.conn().unwrap_or_else(|error| panic!("{error}"));
            let mut session = store::new_session(1, "New chat", "/ws", "", "claude");
            session.updated_at = 1;
            store::create(&conn, &session).unwrap_or_else(|error| panic!("{error}"))
        };
        let own = uuid::Uuid::parse_str(&row(&db, id).chat_id)
            .unwrap_or_else(|error| panic!("{error}"))
            .to_string();
        let project = dir.path().join("claude/projects/-ws");
        std::fs::create_dir_all(&project).unwrap_or_else(|error| panic!("{error}"));
        let record = |id: &str, title: &str| {
            let line = json!({ "type": "ai-title", "aiTitle": title });
            std::fs::write(project.join(format!("{id}.jsonl")), format!("{line}\n"))
                .unwrap_or_else(|error| panic!("{error}"));
        };
        // Kition, started again each time over the same chats.
        let run = || state(with_claude(&db, dir.path()), &db);

        // Opened and quit with nothing said: the chat is as it was.
        let (started, first) = open(&run(), dir.path(), id).await;
        assert!(
            started.contains(&format!("--session-id {own}")),
            "{started}"
        );
        assert_eq!(first, None);
        assert_eq!(row(&db, id).agent_session_id, "");

        // The first message names the chat; Claude Code's own title takes its place.
        let kition = run();
        open(&kition, dir.path(), id).await;
        say(&kition, id, &own, "Plan the year in review\nin detail").await;
        let named = row(&db, id);
        assert_eq!(named.title, "Plan the year in review");
        assert_eq!(named.agent_session_id, own);
        assert!(
            named.updated_at > 1,
            "the history says when it was last used"
        );
        record(&own, "Year in review");
        say(&kition, id, &own, "").await;
        assert_eq!(row(&db, id).title, "Year in review");

        // Quit and opened again: the same conversation.
        let (started, first) = open(&run(), dir.path(), id).await;
        assert!(started.contains(&format!("--resume {own}")), "{started}");
        assert_eq!(first, None);

        // `/clear` begins another conversation, which has no name yet: the chat goes on with that one.
        let later = "2fb1eead-2e6d-4d11-96c4-1b048797d417";
        let kition = run();
        open(&kition, dir.path(), id).await;
        let answer = change(&kition, id, later).await;
        assert_eq!(answer["result"]["content"], json!([]), "{answer}");
        assert_eq!(row(&db, id).title, "New chat");
        assert_eq!(row(&db, id).agent_session_id, later);
        say(&kition, id, later, "Now the harbour").await;
        assert_eq!(row(&db, id).title, "Now the harbour");
        record(later, "The harbour");
        say(&kition, id, later, "").await;
        let (started, _) = open(&run(), dir.path(), id).await;
        assert!(started.contains(&format!("--resume {later}")), "{started}");
        assert_eq!(row(&db, id).title, "The harbour");

        // `/resume` goes back to the first one.
        let kition = run();
        change(&kition, id, &own).await;
        assert_eq!(row(&db, id).title, "Year in review");
        let (started, _) = open(&run(), dir.path(), id).await;
        assert!(started.contains(&format!("--resume {own}")), "{started}");
        change(&kition, id, later).await;

        // Its record is gone: a new conversation, and the window says so.
        std::fs::remove_file(project.join(format!("{later}.jsonl")))
            .unwrap_or_else(|error| panic!("{error}"));
        let (started, first) = open(&run(), dir.path(), id).await;
        assert!(!started.contains("--resume"), "{started}");
        assert_eq!(first, Some(json!({ "conversation": "missing" })));
    }

    /// Claude Code has no record of a conversation that Kition found one of: Restart begins another.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_that_claude_code_cannot_go_on_with_begins_anew_at_restart() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let db = Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        let id = {
            let conn = db.conn().unwrap_or_else(|error| panic!("{error}"));
            let session = store::new_session(1, "New chat", "/ws", "", "claude");
            store::create(&conn, &session).unwrap_or_else(|error| panic!("{error}"))
        };
        let refuses = dir.path().join("refuses");
        std::fs::write(&refuses, "").unwrap_or_else(|error| panic!("{error}"));
        let kition = state(with_claude(&db, dir.path()), &db);
        let (started, _) = open(&kition, dir.path(), id).await;
        assert!(started.contains("--session-id"), "{started}");
        let terminal = kition.agent.external().terminal(id);
        let terminal = terminal.unwrap_or_else(|| panic!("no terminal"));
        for _ in 0..200 {
            if terminal.exited().is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        std::fs::remove_file(&refuses).unwrap_or_else(|error| panic!("{error}"));
        restart(
            State(kition.clone()),
            user(),
            Path(id.to_string()),
            JsonBody(Size::default()),
        )
        .await
        .unwrap_or_else(|error| panic!("{error}"));
        for _ in 0..200 {
            let started = std::fs::read_to_string(dir.path().join("started")).unwrap_or_default();
            if started.lines().count() > 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let started = std::fs::read_to_string(dir.path().join("started")).unwrap_or_default();
        let last = started.lines().last().unwrap_or_default();
        assert!(!last.contains("--session-id"), "{started}");
        let terminal = kition.agent.external().terminal(id);
        assert!(terminal.is_some_and(|terminal| terminal.conversation_missing()));
    }

    /// The conversation is Claude Code's to say, of its own session.
    #[tokio::test(flavor = "multi_thread")]
    async fn another_agent_s_session_has_no_conversation_to_say() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let db = Db::open_in_memory().unwrap_or_else(|error| panic!("{error}"));
        let id = {
            let conn = db.conn().unwrap_or_else(|error| panic!("{error}"));
            let session = store::new_session(1, "New chat", "/ws", "", "codex-terminal");
            store::create(&conn, &session).unwrap_or_else(|error| panic!("{error}"))
        };
        let kition = state(with_claude(&db, dir.path()), &db);
        let answer = change(&kition, id, "2fb1eead-2e6d-4d11-96c4-1b048797d417").await;
        assert_eq!(answer["result"]["isError"], true, "{answer}");
        assert_eq!(row(&db, id).agent_session_id, "");
    }

    #[test]
    fn terminal_kit_writes_each_session_is_its_own_kit_agent() {
        assert_eq!(mcp_session(1).agent(), mcp_session(1).agent());
        assert_ne!(mcp_session(1).agent(), mcp_session(2).agent());
        assert_ne!(mcp_session(1).agent(), kition_kits::tools::process_agent());
    }
}
