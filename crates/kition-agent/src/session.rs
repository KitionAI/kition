//! `POST /agent/sessions/{id}/messages/stream`: one streamed agent turn.

use std::sync::{Arc, Mutex};

use axum::response::Response;
use kition_ai::engine::RuntimeModel;
use kition_core::{AppError, AppResult, now_millis};
use kition_harness::cancel::Cancel;
use kition_harness::driver::{append_live, fail_turn, next_turn};
use kition_harness::events::{
    ApprovalOutcome, ContentBlock, EventBody, MessageSource, QueuedMessage, TurnEndReason,
};
use kition_harness::log::SqliteLog;
use serde::Deserialize;

use crate::catalog::{self, SkillDef};
use crate::providers::TurnFacts;
use crate::run::{Agent, BUSY, Run, TurnGuard};
use crate::sources::{self, LocalSourceInput};
use crate::store::{self, AgentSession};
use crate::stream::{Emitter, TurnStream};
use crate::tools::{documents, exec};
use crate::{attachments, log, prompts, turn};

/// The user's answer to the command approval of the tool call `call_id`
/// (`agent-shell-approval.schema.json#/$defs/response`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ShellApprovalInput {
    pub call_id: String,
    pub decision: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct StreamRequest {
    pub content: String,
    pub prompt_context: String,
    pub attachment_paths: Vec<String>,
    pub local_sources: Vec<LocalSourceInput>,
    /// The document open in the window now; empty (or absent) when none is open, and then the
    /// turn has no open document.
    pub active_document_path: String,
    pub pane_context: String,
    pub execution_mode: String,
    /// How the agent edits kit documents: `live` (the default) or `draft` (standard 2.0 A12).
    pub kit_edit_mode: String,
    pub shell_approval: Option<ShellApprovalInput>,
    pub model_id: String,
    pub runtime_model: Option<RuntimeModel>,
    pub hide_user_message: bool,
    pub language: String,
}

fn pane(value: &str) -> String {
    match value.trim().to_lowercase().as_str() {
        "gallery" => "gallery".to_owned(),
        _ => "document".to_owned(),
    }
}

fn execution_mode(value: &str) -> String {
    match value.trim().to_lowercase().as_str() {
        mode @ ("research" | "preview") => mode.to_owned(),
        _ => "apply".to_owned(),
    }
}

fn kit_edit_mode(value: &str) -> String {
    match value.trim().to_lowercase().as_str() {
        "draft" => "draft".to_owned(),
        _ => "live".to_owned(),
    }
}

/// Whether a model turn can run on `model`: one is configured and speaks a
/// supported wire.
fn check_model(model: Option<&RuntimeModel>) -> Result<(), String> {
    let Some(model) = model else {
        return Err("Configure a text model in Settings before using the agent.".into());
    };
    match model.wire_api.trim() {
        "responses" | "chat_completions" | "anthropic_messages" => Ok(()),
        wire => Err(format!(
            "Provider wire_api={wire:?} is no longer supported; switch to OpenAI Responses, OpenAI Chat Completions, or Anthropic Messages in settings."
        )),
    }
}

/// The `user/message` source kind of a request: an approval resume, a
/// hidden follow-up the client sent, or the person's own message.
fn message_source(approval: bool, hidden: bool) -> &'static str {
    match (approval, hidden) {
        (true, _) => "approval",
        (false, true) => "context-action",
        (false, false) => "user",
    }
}

/// The turn's open document: the one the request names, none when it names none. The window
/// sends the document open now with every turn, so a document closed (or taken out of the chat)
/// since an earlier turn is not brought back from the session row or the turn's deliverables.
fn turn_document(request: &StreamRequest) -> String {
    request.active_document_path.trim().to_owned()
}

/// Loads the caller's live session.
pub async fn owned_session(agent: &Agent, id: i64, user_id: i64) -> AppResult<AgentSession> {
    agent
        .with_db(move |conn| store::find_session(conn, id, user_id))
        .await?
        .ok_or_else(|| AppError::not_found("Agent session not found"))
}

/// Everything a turn needs that can be checked before streaming starts.
pub struct Prepared {
    request: StreamRequest,
    session: AgentSession,
    content: String,
    approval: Option<exec::Approval>,
    local_sources: Vec<sources::LocalSource>,
    /// The inbox id of the turn's message: minted here, or the client's.
    message_id: String,
    /// The session's turn guard, taken by the busy check and held until
    /// the turn's last frame.
    turn: TurnGuard,
}

/// Validates the request; failures become ordinary error responses.
pub async fn prepare(
    agent: &Agent,
    user_id: i64,
    session_id: i64,
    request: StreamRequest,
) -> AppResult<Prepared> {
    let session = owned_session(agent, session_id, user_id).await?;
    // Taken here, not when the turn starts, so no second request can slip
    // in between the check and the turn.
    let turn = agent
        .hold_turn(session_id)
        .ok_or_else(|| AppError::conflict(BUSY))?;
    let content = request.content.trim().to_owned();
    if content.is_empty() {
        return Err(AppError::bad_request("Message content cannot be empty"));
    }
    if crate::external::spec(&session.agent)
        .is_some_and(|spec| spec.protocol == crate::external::Protocol::Terminal)
    {
        return Err(AppError::bad_request(
            "This agent runs in its terminal; type there instead.",
        ));
    }
    if crate::external::is_builtin(&session.agent) {
        check_model(request.runtime_model.as_ref()).map_err(AppError::bad_request)?;
    } else if request.shell_approval.is_some() {
        return Err(AppError::bad_request(
            "Answer an external agent through its approvals route.",
        ));
    }
    let local_sources =
        sources::normalize(&request.local_sources).map_err(AppError::bad_request)?;
    // Last: an `allow_always` decision saves a policy rule, which only an
    // otherwise valid request may do.
    let approval = match &request.shell_approval {
        Some(input) => Some(
            exec::resolve_approval(
                agent,
                session.id,
                input.call_id.trim(),
                input.decision.trim(),
            )
            .await
            .map_err(AppError::bad_request)?,
        ),
        None => None,
    };
    Ok(Prepared {
        request,
        session,
        content,
        approval,
        local_sources,
        message_id: uuid::Uuid::new_v4().to_string(),
        turn,
    })
}

impl Prepared {
    /// Whether Kition Agent answers this session.
    pub fn is_builtin(&self) -> bool {
        crate::external::is_builtin(&self.session.agent)
    }
}

/// Starts the turn and returns the streaming response.
pub async fn start(agent: Agent, user_id: i64, prepared: Prepared) -> Response {
    let (emitter, response) = Emitter::channel();
    if prepared.is_builtin() {
        tokio::spawn(async move { drive(agent, user_id, prepared, emitter).await });
    } else {
        tokio::spawn(async move { drive_external(agent, user_id, prepared, emitter).await });
    }
    response
}

/// The prompt an external agent gets: the person's message, after what
/// Kition knows about the turn (the open document, the pane's context).
fn external_prompt(content: &str, active_document: &str, prompt_context: &str) -> String {
    let mut context = Vec::new();
    // The window's context names the open document itself (`Current document: ...`).
    if !active_document.is_empty() && !prompt_context.contains(active_document) {
        context.push(format!("Open document: {active_document}"));
    }
    if !prompt_context.trim().is_empty() {
        context.push(prompt_context.trim().to_owned());
    }
    if context.is_empty() {
        return content.to_owned();
    }
    format!(
        "<kition-context>\n{}\n</kition-context>\n\n{content}",
        context.join("\n")
    )
}

/// The window's context for a turn of an agent on this computer, with the folders attached to it.
fn external_turn_context(prompt_context: &str, folders: &[sources::LocalSource]) -> String {
    [prompt_context.trim(), &sources::external_context(folders)]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// ACP `McpServer` entries for Kition's own tools: the kit tools, and the
/// session's own server that opens and makes documents (`context.rs`).
fn kition_mcp_servers(agent: &Agent, session_id: i64) -> serde_json::Value {
    match agent.mcp_access(session_id) {
        Some(mcp) => {
            let server = |name: &str, url: &str| {
                serde_json::json!({
                    "type": "http",
                    "name": name,
                    "url": url,
                    "headers": [{ "name": "Kition-Token", "value": mcp.token }],
                })
            };
            serde_json::json!([
                server("kition", &mcp.url),
                server("kition-context", &mcp.context_url)
            ])
        }
        None => serde_json::json!([]),
    }
}

/// The session's live agent, started (and its ACP session opened or
/// loaded) on first use.
async fn external_session(
    agent: &Agent,
    session: &mut AgentSession,
) -> Result<Arc<crate::external::LiveAgent>, String> {
    let mut sessions = agent.external().sessions().lock().await;
    if let Some(live) = sessions.get(&session.id) {
        return Ok(live.clone());
    }
    let spec = crate::external::spec(&session.agent)
        .ok_or_else(|| format!("Unknown agent {:?}", session.agent))?;
    let program = crate::external::locate::find(spec.program).ok_or_else(|| {
        format!(
            "{} is not installed on this computer. Install it from {}, then try again.",
            spec.name, spec.install_url
        )
    })?;
    let cwd = agent.workspace().root().to_path_buf();
    let log = agent.external().log_dir().map(|dir| {
        let _ = std::fs::create_dir_all(&dir);
        dir.join(format!("{}.log", spec.id))
    });
    let args: Vec<String> = spec.args.iter().map(|arg| (*arg).to_owned()).collect();
    let (conn, incoming) = crate::external::rpc::Connection::spawn(
        &program,
        &args,
        &cwd,
        &crate::external::locate::agent_env(),
        log.as_deref(),
    )?;
    let resume = session.agent_session_id.trim().to_owned();
    let resume = (!resume.is_empty()).then_some(resume.as_str());
    let live = match spec.protocol {
        crate::external::Protocol::Terminal => {
            return Err(format!("{} runs in its terminal.", spec.name));
        }
        crate::external::Protocol::Acp => crate::external::LiveAgent::Acp(
            crate::external::acp::AcpSession::open(
                conn,
                incoming,
                crate::external::acp::OpenOptions {
                    id: spec.id,
                    name: spec.name,
                    sign_in: spec.sign_in,
                    cwd: &cwd,
                    mcp_servers: kition_mcp_servers(agent, session.id),
                    resume,
                    instructions: &crate::external::guide::instructions(
                        &crate::external::guide::kit_files(agent.kits()),
                        crate::external::guide::Channel::Chat,
                    ),
                },
            )
            .await?,
        ),
        crate::external::Protocol::AppServer => crate::external::LiveAgent::Codex({
            let mcp = agent.mcp_access(session.id);
            crate::external::codex::CodexSession::open(
                conn,
                incoming,
                crate::external::codex::OpenOptions {
                    cwd: &cwd,
                    mcp: mcp
                        .as_ref()
                        .map(|mcp| (mcp.url.as_str(), mcp.token.as_str())),
                    context_url: mcp.as_ref().map(|mcp| mcp.context_url.as_str()),
                    resume,
                    ephemeral: false,
                    kits: crate::external::guide::kit_files(agent.kits()),
                },
            )
            .await?
        }),
    };
    let live = Arc::new(live);
    session.agent_session_id = live.id().to_owned();
    sessions.insert(session.id, live.clone());
    Ok(live)
}

/// One turn of an external agent.
async fn drive_external(agent: Agent, user_id: i64, prepared: Prepared, emitter: Emitter) {
    let Prepared {
        request,
        mut session,
        content,
        message_id,
        local_sources,
        turn: _turn,
        ..
    } = prepared;
    let stream = TurnStream::new(emitter.clone(), session.id);
    stream.status(true);
    let live = stream.live_sink(agent.hooks(), user_id);
    let active_document = turn_document(&request);
    let attachments = attachments::resolve(agent.workspace(), &request.attachment_paths).await;
    let mut blocks = vec![ContentBlock::text(external_prompt(
        &content,
        &active_document,
        &external_turn_context(&request.prompt_context, &local_sources),
    ))];
    blocks.extend(
        attachments
            .iter()
            .filter(|attachment| !attachment.image_url.is_empty())
            .map(|attachment| ContentBlock::Image {
                url: attachment.image_url.clone(),
            }),
    );
    let message = QueuedMessage {
        id: message_id,
        content: blocks,
        source: MessageSource::new(message_source(false, request.hide_user_message)),
    };
    let log: Arc<dyn kition_harness::log::SessionLog> =
        Arc::new(SqliteLog::new(agent.db().clone()));
    let key = log::log_key(session.id);
    let acp = match external_session(&agent, &mut session).await {
        Ok(acp) => acp,
        Err(error) => {
            if let Err(log_error) = fail_turn(log.as_ref(), &key, &live, Some(&message), &error) {
                tracing::warn!(error = %log_error, "could not log the failed turn");
            }
            stream.close();
            return;
        }
    };
    let cancel = Cancel::default();
    let _tracked = agent.track_cancel(session.id, &cancel);
    let session_id = session.id;
    let asker = agent.clone();
    let io = crate::external::turn::TurnIo {
        log,
        key,
        live,
        revision: agent.stream_revision(session.id),
        provider: session.agent.clone(),
        cancel,
        ask: Arc::new(move |call_id: &str| asker.external().ask(session_id, call_id)),
    };
    let (reason, reply) = acp.run_turn(&io, message).await;
    agent.external().drop_waits(session.id);
    if reason == TurnEndReason::Failed && acp_is_gone(&agent, session.id, &acp).await {
        tracing::info!(
            session = session.id,
            "external agent stopped; it restarts on the next turn"
        );
    }
    session.active_document_path = active_document;
    if (session.title == "New chat" || session.title.trim().is_empty())
        && reason == TurnEndReason::Completed
        && !reply.trim().is_empty()
    {
        session.title = prompts::title_from(&reply, &content);
    }
    let _ = agent
        .with_db(move |conn| store::save_session(conn, &mut session))
        .await;
    stream.close();
}

/// Drops a session's agent after a failed turn when its process has
/// exited, so the next turn starts a new one. True when it was dropped.
async fn acp_is_gone(
    agent: &Agent,
    session_id: i64,
    acp: &Arc<crate::external::LiveAgent>,
) -> bool {
    if acp.is_alive() {
        return false;
    }
    agent.external().sessions().lock().await.remove(&session_id);
    true
}

/// The `approval/decided` outcome of a decision: a rule the user saved is a
/// policy change, not a session fact, so both allows are `allowed-once`.
fn approval_outcome(decision: &str) -> ApprovalOutcome {
    if decision == exec::DENY {
        ApprovalOutcome::Rejected
    } else {
        ApprovalOutcome::AllowedOnce
    }
}

/// Saves the session row after a turn: its title from the first completed
/// reply (`titled` is the prompt and the reply), the document the turn
/// delivered last, and `updated_at`.
pub(crate) async fn finish(run: &Run, mut session: AgentSession, titled: Option<(&str, String)>) {
    if let Some((prompt, reply)) = titled
        && (session.title == "New chat" || session.title.trim().is_empty())
    {
        session.title = prompts::title_from(&reply, prompt);
    }
    session.active_document_path = run.active_document_path.clone();
    let events = log::read_session(&run.agent, run.session_id)
        .await
        .unwrap_or_default();
    let turn = next_turn(&events).saturating_sub(1);
    if let Some(path) =
        log::recent_deliverables(&events, turn.max(1), 1, documents::is_editable_document)
            .into_iter()
            .next()
    {
        session.active_document_path = path;
    }
    session.updated_at = now_millis();
    let _ = run
        .agent
        .with_db(move |conn| store::save_session(conn, &mut session))
        .await;
}

async fn drive(agent: Agent, user_id: i64, prepared: Prepared, emitter: Emitter) {
    let Prepared {
        request,
        mut session,
        content,
        approval,
        local_sources,
        message_id,
        turn,
    } = prepared;
    let stream = TurnStream::new(emitter.clone(), session.id);
    stream.status(true);
    let active_document = turn_document(&request);
    // One read of the log before the turn serves the image defaults below.
    let history = log::read_session(&agent, session.id)
        .await
        .unwrap_or_default();
    session.active_document_path = active_document.clone();
    let attachments = attachments::resolve(agent.workspace(), &request.attachment_paths).await;
    let run = Arc::new(Run {
        agent: agent.clone(),
        emitter: emitter.clone(),
        live: stream.live_sink(agent.hooks(), user_id),
        user_id,
        session_id: session.id,
        active_document_path: active_document.clone(),
        execution_mode: execution_mode(&request.execution_mode),
        kit_edit_mode: kit_edit_mode(&request.kit_edit_mode),
        pane: pane(&request.pane_context),
        model: request.runtime_model.clone().unwrap_or_default(),
        provider_route: request
            .runtime_model
            .as_ref()
            .map(|model| model.provider_type.trim().to_owned())
            .unwrap_or_default(),
        prompt: content.clone(),
        attachments,
        local_sources,
        approved_command: Mutex::new(
            approval
                .as_ref()
                .filter(|a| a.decision == exec::ALLOW_ONCE)
                .map(|a| a.command.clone()),
        ),
        language: request.language.trim().to_owned(),
        source: message_source(approval.is_some(), request.hide_user_message),
        message_id,
        earlier_turns: next_turn(&history) > 1,
    });
    if let Some(approval) = &approval {
        // The decision lands before the turn that resumes the paused call.
        let log = SqliteLog::new(agent.db().clone());
        let decided = EventBody::ApprovalDecided {
            id: format!("approval:{}", approval.call_id),
            outcome: approval_outcome(&approval.decision),
        };
        if let Err(error) = append_live(&log, &log::log_key(session.id), &run.live, decided) {
            tracing::warn!(error = %error, "could not log the approval decision");
            drop(turn);
            stream.close();
            return;
        }
    }
    session.model_id = request.model_id.trim().to_owned();
    let mut saved = session.clone();
    let _ = agent
        .with_db(move |conn| store::save_session(conn, &mut saved))
        .await;
    let has_documents = !active_document.is_empty()
        || !request.prompt_context.trim().is_empty()
        || !run.local_sources.is_empty();
    let all_skills = catalog::skills(agent.workspace().root());
    let skills: Vec<SkillDef> = catalog::match_skills(&all_skills, &content, has_documents);
    let facts = TurnFacts {
        prompt_context: request.prompt_context,
        skills,
        hosted_web_search: run.model.supports_hosted_web_search(),
        recent_images: {
            let mut images = log::recent_deliverables(&history, 0, 8, log::is_image_path);
            images.reverse();
            images
        },
    };
    turn::drive(&run, session, &content, facts, turn).await;
    stream.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_modes() {
        assert_eq!(pane("Design"), "document");
        assert_eq!(pane("browser"), "document");
        assert_eq!(execution_mode("PREVIEW"), "preview");
        assert_eq!(kit_edit_mode("Draft"), "draft");
        assert_eq!(kit_edit_mode(""), "live");
        assert_eq!(kit_edit_mode("merge"), "live");
    }

    #[test]
    fn both_allows_are_allowed_once() {
        assert_eq!(
            approval_outcome(exec::ALLOW_ONCE),
            ApprovalOutcome::AllowedOnce
        );
        assert_eq!(
            approval_outcome(exec::ALLOW_ALWAYS),
            ApprovalOutcome::AllowedOnce
        );
        assert_eq!(approval_outcome(exec::DENY), ApprovalOutcome::Rejected);
    }

    #[test]
    fn external_prompts_carry_the_open_document() {
        assert_eq!(external_prompt("hi", "", " "), "hi");
        assert_eq!(
            external_prompt("hi", "Deck.kslide", ""),
            "<kition-context>\nOpen document: Deck.kslide\n</kition-context>\n\nhi"
        );
    }

    #[test]
    fn external_prompts_name_the_attached_folders() {
        let folders = [sources::LocalSource {
            id: "notes".into(),
            label: "Notes".into(),
            root: "/Users/me/Notes".into(),
            git: false,
        }];
        assert_eq!(external_turn_context(" ", &[]), "");
        assert_eq!(
            external_prompt(
                "hi",
                "",
                &external_turn_context("Mentioned: A.md", &folders)
            ),
            "<kition-context>\nMentioned: A.md\nLocal folders the person attached to this message. Read them with your own tools; write nothing in them:\n- Notes: /Users/me/Notes\n</kition-context>\n\nhi"
        );
    }

    #[test]
    fn names_who_sent_the_message() {
        assert_eq!(message_source(true, true), "approval");
        assert_eq!(message_source(false, true), "context-action");
        assert_eq!(message_source(false, false), "user");
    }
}
