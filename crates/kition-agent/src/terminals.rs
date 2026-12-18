//! The terminal of a session whose agent runs in one (Claude Code, Codex
//! in its command line): `GET .../terminal` streams its output as NDJSON
//! (`{"seq", "data"}` with base64 bytes, then `{"exited"}`), starting it on
//! first use; `POST .../terminal/input`, `/resize` and `/restart` drive it
//! (`contracts/runtime/agent-terminal.schema.json`).

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::response::Response;
use base64::Engine;
use kition_core::{AppError, AppResult};
use kition_http::{CurrentUser, JsonBody, ok};
use serde::Deserialize;
use serde_json::json;

use crate::external::terminal::{self, Launch, Terminal};
use crate::external::{AgentSpec, Protocol, locate, spec};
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
    let claude_config = match (spec.id, &mcp, agent.external().dir()) {
        ("claude", Some(mcp), Some(dir)) => Some(
            terminal::claude_mcp_config(
                dir,
                session.id,
                &mcp.url,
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
    let args = terminal::args(
        spec.id,
        mcp.as_ref().map(|mcp| mcp.url.as_str()),
        mcp.as_ref().map(|mcp| mcp.context_url.as_str()),
        claude_config.as_deref(),
        &crate::external::guide::instructions(
            &crate::external::guide::kit_files(agent.kits()),
            crate::external::guide::Channel::Terminal,
        ),
    );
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
    Ok(terminal)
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
