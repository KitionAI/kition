//! The `/agent` HTTP API.

use axum::Router;
use axum::extract::{FromRef, Path, Query, State};
use axum::response::Response;
use axum::routing::{get, post};
use kition_ai::chat::{AiGate, require_account};
use kition_core::{AppError, AppResult};
use kition_http::{AuthConfig, CurrentUser, JsonBody, ok};
use kition_store::chats;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog;
use crate::execpolicy::{Decision, Policy, Rule};
use crate::mcp::ServerConfig;
use crate::run::Agent;
use crate::session::{self, StreamRequest};
use crate::store::{self, AgentSession};

#[derive(Clone)]
pub struct AgentState {
    pub auth: AuthConfig,
    pub agent: Agent,
    pub ai_gate: AiGate,
    /// The identity of the workspace the runtime serves.
    pub workspace_id: String,
}

impl FromRef<AgentState> for AuthConfig {
    fn from_ref(state: &AgentState) -> Self {
        state.auth.clone()
    }
}

pub fn router(state: AgentState) -> Router {
    Router::new()
        .route("/agent/capabilities", get(capabilities))
        .route("/agent/agents", get(agents))
        .route("/agent/agents/{id}/check", post(check_agent))
        .route("/agent/skills", get(skills))
        .route("/agent/sessions", get(list_sessions).post(create_session))
        .route(
            "/agent/sessions/{id}",
            axum::routing::patch(update_session).delete(delete_session),
        )
        .route(
            "/agent/sessions/{id}/session-events",
            get(list_session_events),
        )
        .route("/agent/sessions/{id}/messages/stream", post(stream))
        .route("/agent/sessions/{id}/cancel", post(cancel))
        .route("/agent/sessions/{id}/approvals", post(answer_approval))
        .route(
            "/agent/sessions/{id}/terminal",
            get(crate::terminals::stream),
        )
        .route(
            "/agent/sessions/{id}/terminal/input",
            post(crate::terminals::input),
        )
        .route(
            "/agent/sessions/{id}/terminal/resize",
            post(crate::terminals::resize),
        )
        .route(
            "/agent/sessions/{id}/terminal/restart",
            post(crate::terminals::restart),
        )
        .route(
            "/agent/sessions/{id}/terminal/document",
            post(crate::context::set_document),
        )
        .route(
            "/agent/sessions/{id}/terminal/conversation",
            post(crate::terminals::conversation),
        )
        .route("/agent/sessions/{id}/mcp", post(crate::context::mcp))
        .route(
            "/agent/sessions/{id}/mcp/kits",
            post(crate::terminals::kits_mcp),
        )
        .route(
            "/agent/exec-policy/rules",
            get(list_rules).post(upsert_rule).delete(delete_rule),
        )
        .route(
            "/agent/mcp/servers",
            get(list_mcp).post(upsert_mcp).delete(delete_mcp),
        )
        .route("/agent/mcp/reload", post(reload_mcp))
        .with_state(state)
}

fn parse_id(raw: &str) -> AppResult<i64> {
    raw.trim()
        .parse()
        .map_err(|_| AppError::bad_request("Invalid session ID"))
}

async fn capabilities(State(state): State<AgentState>, _user: CurrentUser) -> Response {
    ok(catalog::capabilities(state.agent.workspace().root()))
}

/// Kition Agent and the external agents, with whether each is installed
/// (`contracts/runtime/agent-agents.schema.json`).
async fn agents(_user: CurrentUser) -> AppResult<Response> {
    let items = tokio::task::spawn_blocking(crate::external::statuses)
        .await
        .map_err(|_| AppError::internal("Failed to list agents"))?;
    Ok(ok(json!({ "items": items })))
}

/// Starts an installed agent and opens a session without a prompt, to
/// show in Settings whether it is ready (signed in, speaking a protocol
/// version Kition knows).
async fn check_agent(
    State(state): State<AgentState>,
    _user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let spec = crate::external::spec(id.trim())
        .ok_or_else(|| AppError::not_found(format!("Unknown agent {id:?}")))?;
    let cwd = state.agent.workspace().root().to_path_buf();
    Ok(ok(crate::external::check(spec, &cwd).await))
}

async fn skills(State(state): State<AgentState>, _user: CurrentUser) -> Response {
    ok(json!({ "items": catalog::public_skills(&catalog::skills(state.agent.workspace().root())) }))
}

/// A session, and what of it is in no column of its row.
#[derive(Serialize)]
struct Listed {
    #[serde(flatten)]
    session: AgentSession,
    /// An earlier version gave it its number, here: what that version's page kept by it is this chat's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    earlier: bool,
    /// The number of its log's last event: what the page reads on from when it has fewer.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_event: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ListQuery {
    /// The sessions the page has open, by their numbers: `7,12`.
    open: String,
}

/// The workspace's latest 100 sessions, then the pinned ones and the ones open in the page that are
/// older (`contracts/runtime/agent-sessions.schema.json`).
async fn list_sessions(
    State(state): State<AgentState>,
    user: CurrentUser,
    Query(query): Query<ListQuery>,
) -> AppResult<Response> {
    let root = state.agent.workspace().root_text();
    let user_id = user.id;
    let workspace_id = state.workspace_id.clone();
    let items = state
        .agent
        .with_db(move |conn| {
            let last_events = chats::last_events(conn, &workspace_id)?;
            let last_earlier = chats::last_earlier(conn)?;
            let mut items = store::list_sessions(conn, user_id, &root)?;
            let mut older = store::pinned_sessions(conn, user_id, &root)?;
            older.retain(|pinned| items.iter().all(|session| session.id != pinned.id));
            items.extend(older);
            for id in query
                .open
                .split(',')
                .filter_map(|id| id.parse::<i64>().ok())
            {
                if items.iter().all(|session| session.id != id) {
                    items.extend(store::session_of(conn, id, user_id, &root)?);
                }
            }
            items
                .into_iter()
                .map(|session| {
                    // One that predates workspaces is of none.
                    let last_event = if session.workspace_id == workspace_id {
                        last_events.get(&session.id).copied()
                    } else {
                        chats::last_event(conn, session.id)?
                    };
                    Ok(Listed {
                        earlier: session.id <= last_earlier,
                        session,
                        last_event,
                    })
                })
                .collect::<AppResult<Vec<_>>>()
        })
        .await
        .map_err(|_| AppError::internal("Failed to load agent sessions"))?;
    Ok(ok(json!({ "items": items })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CreateSession {
    title: String,
    active_document_path: String,
    /// `kition` (the default) or an external agent's id.
    agent: String,
}

async fn create_session(
    State(state): State<AgentState>,
    user: CurrentUser,
    JsonBody(request): JsonBody<CreateSession>,
) -> AppResult<Response> {
    let title = match request.title.trim() {
        "" => "New chat",
        title => title,
    };
    let agent = match request.agent.trim() {
        "" | "kition" => "kition",
        id => {
            crate::external::spec(id)
                .ok_or_else(|| AppError::bad_request(format!("Unknown agent {id:?}")))?
                .id
        }
    };
    let mut session = store::new_session(
        user.id,
        title,
        &state.agent.workspace().root_text(),
        request.active_document_path.trim(),
        agent,
    );
    // With the session, not at the next look: a workspace moved before it brings the chat along.
    session.workspace_id = state.workspace_id.clone();
    let row = session.clone();
    session.id = state
        .agent
        .with_db(move |conn| store::create(conn, &row))
        .await
        .map_err(|_| AppError::internal("Failed to create agent session"))?;
    Ok(ok(session))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UpdateSession {
    title: Option<String>,
    own_title: Option<String>,
    pinned: Option<bool>,
    earlier: bool,
}

/// Names a chat or pins it, and answers it as it is then.
async fn update_session(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(request): JsonBody<UpdateSession>,
) -> AppResult<Response> {
    let session = session::owned_session(&state.agent, parse_id(&id)?, user.id).await?;
    let named = |title: Option<String>| match title.map(|title| title.trim().to_owned()) {
        Some(title) if title.is_empty() => Err(AppError::bad_request("A chat's title is empty")),
        title => Ok(title),
    };
    let change = store::SessionChange {
        title: named(request.title)?,
        own_title: named(request.own_title)?,
        pinned: request.pinned,
        earlier: request.earlier,
    };
    let last_earlier = state
        .agent
        .with_db(move |conn| {
            store::update_session(conn, session.id, &change)?;
            chats::last_earlier(conn)
        })
        .await
        .map_err(|_| AppError::internal("Failed to update agent session"))?;
    Ok(ok(Listed {
        earlier: session.id <= last_earlier,
        session: session::owned_session(&state.agent, session.id, user.id).await?,
        last_event: None,
    }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct DeleteQuery {
    /// Only when nothing was done with the chat: nobody asked for it to go.
    unused: bool,
}

async fn delete_session(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> AppResult<Response> {
    let session = session::owned_session(&state.agent, parse_id(&id)?, user.id).await?;
    if query.unused {
        let root = state.agent.workspace().root().to_path_buf();
        let row = session.clone();
        let turn = state.agent.hold_turn(session.id);
        let gone = turn.is_some()
            && state
                .agent
                .with_db(move |conn| store::discard_session(conn, &row, &root))
                .await
                .map_err(|_| AppError::internal("Failed to delete agent session"))?;
        if !gone {
            return Ok(ok(json!({ "deleted": false })));
        }
    } else {
        state
            .agent
            .with_db(move |conn| store::delete_session(conn, session.id))
            .await
            .map_err(|_| AppError::internal("Failed to delete agent session"))?;
    }
    // Its turn ends with it, also one whose agent is still starting.
    state.agent.cancel_turn(session.id);
    state.agent.forget_session(session.id);
    state.agent.external().forget(session.id).await;
    Ok(ok(json!({ "deleted": true })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EventsQuery {
    after: Option<u64>,
}

/// The session event log (`contracts/runtime/agent-session-events.schema.json`).
async fn list_session_events(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    Query(query): Query<EventsQuery>,
) -> AppResult<Response> {
    let session = session::owned_session(&state.agent, parse_id(&id)?, user.id).await?;
    let log = kition_harness::log::SqliteLog::new(state.agent.db().clone());
    let (items, next_after) =
        tokio::task::spawn_blocking(move || crate::log::read_events(&log, session.id, query.after))
            .await
            .map_err(|_| AppError::internal("Failed to load agent session events"))?
            .map_err(|_| AppError::internal("Failed to load agent session events"))?;
    let mut page = json!({ "items": items });
    if let Some(next_after) = next_after {
        page["next_after"] = json!(next_after);
    }
    Ok(ok(page))
}

async fn stream(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(request): JsonBody<StreamRequest>,
) -> AppResult<Response> {
    let prepared = session::prepare(&state.agent, user.id, parse_id(&id)?, request).await?;
    // An external agent brings its own model and sign-in.
    if prepared.is_builtin() {
        require_account(&state.ai_gate, prepared.runtime_model())?;
    }
    Ok(session::start(state.agent.clone(), user.id, prepared).await)
}

/// Stops the session's running turn.
async fn cancel(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let session = session::owned_session(&state.agent, parse_id(&id)?, user.id).await?;
    let cancelled = state.agent.cancel_turn(session.id);
    Ok(ok(json!({ "cancelled": cancelled })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ApprovalAnswer {
    call_id: String,
    option_id: String,
}

/// The user's answer to an external agent's permission request
/// (`contracts/runtime/agent-approval.schema.json`).
async fn answer_approval(
    State(state): State<AgentState>,
    user: CurrentUser,
    Path(id): Path<String>,
    JsonBody(answer): JsonBody<ApprovalAnswer>,
) -> AppResult<Response> {
    let session = session::owned_session(&state.agent, parse_id(&id)?, user.id).await?;
    let delivered =
        state
            .agent
            .external()
            .answer(session.id, answer.call_id.trim(), answer.option_id.trim());
    if !delivered {
        return Err(AppError::conflict(
            "This request is no longer waiting for an answer.",
        ));
    }
    Ok(ok(json!({ "answered": true })))
}

fn rule_view(rule: &Rule) -> Value {
    let mut view = json!({ "prefix": rule.prefix, "decision": rule.decision.as_str() });
    if !rule.justification.is_empty() {
        view["justification"] = json!(rule.justification);
    }
    if Policy::is_builtin(rule) {
        view["builtin"] = json!(true);
    }
    view
}

async fn list_rules(State(state): State<AgentState>, _user: CurrentUser) -> Response {
    let policy = state.agent.policy();
    let items: Vec<Value> = policy.rules().iter().map(rule_view).collect();
    let path = policy
        .path()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    ok(json!({ "items": items, "path": path }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RuleRequest {
    prefix: Vec<String>,
    decision: String,
    justification: String,
}

fn clean_prefix(prefix: Vec<String>) -> Vec<String> {
    prefix
        .into_iter()
        .map(|token| token.trim().to_owned())
        .filter(|token| !token.is_empty())
        .collect()
}

async fn upsert_rule(
    State(state): State<AgentState>,
    _user: CurrentUser,
    JsonBody(request): JsonBody<RuleRequest>,
) -> AppResult<Response> {
    let prefix = clean_prefix(request.prefix);
    if prefix.is_empty() {
        return Err(AppError::bad_request("prefix is required"));
    }
    let decision = Decision::parse(&request.decision)
        .ok_or_else(|| AppError::bad_request("decision must be allow | prompt | forbidden"))?;
    let mut policy = state.agent.policy_mut();
    policy.add_rule(Rule {
        prefix: prefix.clone(),
        decision,
        justification: request.justification.trim().to_owned(),
    });
    policy
        .save()
        .map_err(|error| AppError::internal(format!("failed to persist exec policy: {error}")))?;
    Ok(ok(
        json!({ "saved": true, "prefix": prefix, "decision": decision.as_str() }),
    ))
}

async fn delete_rule(
    State(state): State<AgentState>,
    _user: CurrentUser,
    JsonBody(request): JsonBody<RuleRequest>,
) -> AppResult<Response> {
    let prefix = clean_prefix(request.prefix);
    if prefix.is_empty() {
        return Err(AppError::bad_request("prefix is required"));
    }
    let mut policy = state.agent.policy_mut();
    let removed = policy.remove_rule(&prefix);
    if removed {
        policy.save().map_err(|error| {
            AppError::internal(format!("failed to persist exec policy: {error}"))
        })?;
    }
    Ok(ok(json!({ "removed": removed, "prefix": prefix })))
}

async fn list_mcp(State(state): State<AgentState>, _user: CurrentUser) -> AppResult<Response> {
    let mcp = state.agent.mcp();
    let configs = mcp
        .configs()
        .map_err(|error| AppError::internal(format!("failed to read mcp config: {error}")))?;
    let statuses = mcp.statuses().await;
    let items: Vec<Value> = configs
        .into_iter()
        .map(|config| {
            let status = statuses.get(&config.name).cloned().unwrap_or_default();
            json!({ "config": config, "status": status })
        })
        .collect();
    Ok(ok(
        json!({ "items": items, "tools": mcp.tools().await, "path": mcp.path() }),
    ))
}

async fn upsert_mcp(
    State(state): State<AgentState>,
    _user: CurrentUser,
    JsonBody(config): JsonBody<ServerConfig>,
) -> AppResult<Response> {
    let config = config.normalized();
    config.validate().map_err(AppError::bad_request)?;
    let name = config.name.clone();
    state
        .agent
        .mcp()
        .upsert(config)
        .await
        .map_err(|error| AppError::internal(format!("failed to persist mcp config: {error}")))?;
    Ok(ok(json!({ "saved": true, "name": name })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct NameRequest {
    name: String,
}

async fn delete_mcp(
    State(state): State<AgentState>,
    _user: CurrentUser,
    JsonBody(request): JsonBody<NameRequest>,
) -> AppResult<Response> {
    let name = request.name.trim().to_owned();
    if name.is_empty() {
        return Err(AppError::bad_request("name is required"));
    }
    let removed = state
        .agent
        .mcp()
        .delete(&name)
        .await
        .map_err(|error| AppError::internal(format!("failed to update mcp config: {error}")))?;
    Ok(ok(json!({ "removed": removed, "name": name })))
}

async fn reload_mcp(State(state): State<AgentState>, _user: CurrentUser) -> AppResult<Response> {
    let mcp = state.agent.mcp();
    mcp.reload()
        .await
        .map_err(|error| AppError::internal(format!("failed to reload mcp: {error}")))?;
    Ok(ok(
        json!({ "reloaded": true, "tools": mcp.tools().await.len() }),
    ))
}
