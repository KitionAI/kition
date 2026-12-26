//! The terminal of a session whose agent runs in one (Claude Code, Codex
//! in its command line): `GET .../terminal` streams its output as NDJSON
//! (`{"seq", "data"}` with base64 bytes, then `{"exited"}`), starting it on
//! first use; `POST .../terminal/input`, `/resize` and `/restart` drive it
//! (`contracts/runtime/agent-terminal.schema.json`).
//!
//! The agent reaches the kit tools at `POST .../mcp/kits`, the session's own
//! route ([`kits_mcp`]), as an agent of its own: each kit write it asks for
//! is logged in the session's log as `tool/call` when it starts and
//! `tool/result` with the kit's receipt (or error) when it ends, inside a
//! turn opened at the first write and ended when the terminal exits, after
//! the writes under way. So the window reads what the session changed as it
//! reads a chat turn's changes.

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
use crate::routes::AgentState;
use crate::run::Agent;
use crate::session::owned_session;
use crate::store::AgentSession;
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

/// Starts the session's agent in a new terminal.
fn start(
    agent: &Agent,
    session: &AgentSession,
    spec: &AgentSpec,
    size: &Size,
) -> AppResult<Arc<Terminal>> {
    let program = locate::find(spec.program).ok_or_else(|| {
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
    let mut args = terminal::args(
        spec.id,
        mcp.as_ref().map(|mcp| mcp.kits_url.as_str()),
        mcp.as_ref().map(|mcp| mcp.context_url.as_str()),
        claude_config.as_deref(),
        &crate::external::guide::instructions(
            &crate::external::guide::kit_files(agent.kits()),
            crate::external::guide::Channel::Terminal,
        ),
    );
    if spec.id == "claude" {
        let path = |name| std::env::var_os(name).map(std::path::PathBuf::from);
        let theme = terminal::claude_theme(
            path("CLAUDE_CONFIG_DIR").as_deref(),
            path("HOME").or_else(|| path("USERPROFILE")).as_deref(),
        );
        args.extend(terminal::claude_colors(theme.as_deref()));
    }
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
    agent.external().set_terminal(session.id, terminal.clone());
    end_turn_on_exit(agent.clone(), session.id, &terminal);
    Ok(terminal)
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
        None => start(&state.agent, &session, spec, &size)?,
    };
    let (emitter, response) = Emitter::channel();
    tokio::spawn(follow(terminal, emitter, query.after));
    Ok(response)
}

async fn follow(terminal: Arc<Terminal>, emitter: Emitter, after: u64) {
    let mut watch = terminal.watch();
    let mut last = after;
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
    start(&state.agent, &session, spec, &size)?;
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
            hooks: None,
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

    #[test]
    fn terminal_kit_writes_each_session_is_its_own_kit_agent() {
        assert_eq!(mcp_session(1).agent(), mcp_session(1).agent());
        assert_ne!(mcp_session(1).agent(), mcp_session(2).agent());
        assert_ne!(mcp_session(1).agent(), kition_kits::tools::process_agent());
    }
}
