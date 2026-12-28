//! `POST /agent/sessions/{id}/messages/stream`: one streamed agent turn.

use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    // Taken here, not when the turn starts, so no second request can slip in between the check
    // and the turn; and before the row is read, so that an unused chat is not taken away under it.
    let turn = agent
        .hold_turn(session_id)
        .ok_or_else(|| AppError::conflict(BUSY))?;
    let session = owned_session(agent, session_id, user_id).await?;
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

    /// The model the request names for Kition Agent.
    pub fn runtime_model(&self) -> Option<&RuntimeModel> {
        self.request.runtime_model.as_ref()
    }
}

/// Starts the turn and returns the streaming response.
pub async fn start(agent: Agent, user_id: i64, prepared: Prepared) -> Response {
    let (emitter, response) = Emitter::channel();
    if prepared.is_builtin() {
        tokio::spawn(async move { drive(agent, user_id, prepared, emitter).await });
    } else {
        tokio::spawn(async move { drive_external(agent, prepared, emitter).await });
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

/// How long an outside agent may take to start and open its session.
const START_WAIT: Duration = Duration::from_secs(120);

/// Why a turn has no agent to run on.
enum NoAgent {
    /// The person stopped the turn while the agent started.
    Stopped,
    Failed(String),
}

/// The session's live agent, started (and its ACP session opened or
/// loaded) on first use. Other chats go on while it starts.
async fn external_session(
    agent: &Agent,
    session: &mut AgentSession,
    cancel: &Cancel,
) -> Result<Arc<crate::external::LiveAgent>, NoAgent> {
    if let Some(live) = agent.external().sessions().lock().await.get(&session.id) {
        // Cleared when the agent did not take the first message; it may take this one.
        session.agent_session_id = live.id().to_owned();
        return Ok(live.clone());
    }
    let started = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(NoAgent::Stopped),
        started = tokio::time::timeout(START_WAIT, start_external(agent, session)) => started,
    };
    let live = match started {
        Ok(Ok(live)) => Arc::new(live),
        Ok(Err(error)) => return Err(NoAgent::Failed(error)),
        Err(_) => {
            return Err(NoAgent::Failed(format!(
                "{} did not start within {} seconds. Check that it runs in a terminal, then send your message again.",
                crate::external::spec(&session.agent)
                    .map_or(session.agent.as_str(), |spec| spec.name),
                START_WAIT.as_secs()
            )));
        }
    };
    let mut sessions = agent.external().sessions().lock().await;
    // A deleted chat is stopped before it is forgotten, so its agent is not kept here.
    if cancel.is_cancelled() {
        live.close();
        return Err(NoAgent::Stopped);
    }
    session.agent_session_id = live.id().to_owned();
    sessions.insert(session.id, live.clone());
    Ok(live)
}

/// Starts the session's agent and opens its session there. Dropped before
/// it is done, it takes the process with it.
async fn start_external(
    agent: &Agent,
    session: &AgentSession,
) -> Result<crate::external::LiveAgent, String> {
    let spec = crate::external::spec(&session.agent)
        .ok_or_else(|| format!("Unknown agent {:?}", session.agent))?;
    let program = agent.external().find(spec.program).ok_or_else(|| {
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
    Ok(live)
}

/// One turn of an external agent.
async fn drive_external(agent: Agent, prepared: Prepared, emitter: Emitter) {
    let Prepared {
        request,
        mut session,
        content,
        message_id,
        local_sources,
        turn,
        ..
    } = prepared;
    let stream = TurnStream::new(emitter.clone(), session.id);
    stream.status(true);
    let live = stream.live_sink();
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
    let session_id = session.id;
    let asker = agent.clone();
    let io = crate::external::turn::TurnIo {
        log: Arc::new(SqliteLog::new(agent.db().clone())),
        key: log::log_key(session.id),
        live,
        revision: agent.stream_revision(session.id),
        provider: session.agent.clone(),
        cancel: turn.cancel.clone(),
        ask: Arc::new(move |call_id: &str| asker.external().ask(session_id, call_id)),
    };
    let acp = match external_session(&agent, &mut session, &io.cancel).await {
        Ok(acp) => acp,
        Err(NoAgent::Stopped) => {
            crate::external::turn::stopped_before_start(&io, message);
            stream.close();
            return;
        }
        Err(NoAgent::Failed(error)) => {
            let logged = fail_turn(io.log.as_ref(), &io.key, &io.live, Some(&message), &error);
            if let Err(log_error) = logged {
                tracing::warn!(error = %log_error, "could not log the failed turn");
            }
            stream.close();
            return;
        }
    };
    // Before the turn, so that a chat Kition was quit in the middle of can be reopened too.
    save(&agent, &session).await;
    let (reason, reply) = acp.run_turn(&io, message).await;
    if !acp.has_begun() {
        session.agent_session_id.clear();
    }
    agent.external().drop_waits(session.id);
    if acp_is_gone(&agent, session.id, &acp).await {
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
    save(&agent, &session).await;
    stream.close();
}

/// Saves the session's row.
async fn save(agent: &Agent, session: &AgentSession) {
    let mut row = session.clone();
    let _ = agent
        .with_db(move |conn| store::save_session(conn, &mut row))
        .await;
}

/// Drops a session's agent when its process has exited, or was ended because
/// it did not stop, so the next turn starts a new one. True when it was
/// dropped.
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
    let events = log::read_turns(&run.agent, run.session_id)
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
    let history = log::read_turns(&agent, session.id)
        .await
        .unwrap_or_default();
    session.active_document_path = active_document.clone();
    let attachments = attachments::resolve(agent.workspace(), &request.attachment_paths).await;
    let run = Arc::new(Run {
        agent: agent.clone(),
        emitter: emitter.clone(),
        live: stream.live_sink(),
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

    /// Chats with an outside agent that a script plays.
    #[cfg(unix)]
    mod outside_agents {
        use std::path::{Path, PathBuf};
        use std::time::Duration;

        use super::*;
        use crate::providers::testing::{Fixture, fixture};

        /// Answers as a well-behaved agent does.
        const ANSWERS: &str = r#"
            initialize) say '"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
            session/new) say '"result":{"sessionId":"s1"}' ;;
            session/load) say '"result":{}' ;;
            session/prompt) say '"result":{"stopReason":"end_turn"}' ;;"#;

        struct Chats {
            fixture: Fixture,
            dir: tempfile::TempDir,
        }

        impl Chats {
            /// `cases` are the script's answers by method, before [`ANSWERS`].
            fn new(cases: &str) -> Self {
                use std::os::unix::fs::PermissionsExt;
                let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
                let program = dir.path().join("agent");
                let script = format!(
                    r#"#!/bin/sh
cd "$(dirname "$0")"
echo started >> starts
say() {{ echo "{{\"jsonrpc\":\"2.0\",\"id\":$id,$1}}"; }}
while read -r line; do
    method=$(echo "$line" | sed -n 's/.*"method":"\([^"]*\)".*/\1/p')
    id=$(echo "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    echo "$method" >> seen
    case "$method" in{cases}{ANSWERS}
    esac
done
"#
                );
                std::fs::write(&program, script).unwrap_or_else(|error| panic!("{error}"));
                std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
                    .unwrap_or_else(|error| panic!("{error}"));
                let fixture = fixture("document");
                let grok = crate::external::spec("grok").map(|spec| spec.program);
                fixture
                    .run
                    .agent
                    .external()
                    .stand_in(grok.unwrap_or_default(), program);
                Self { fixture, dir }
            }

            fn agent(&self) -> &Agent {
                &self.fixture.run.agent
            }

            async fn chat(&self) -> i64 {
                let row = store::new_session(1, "New chat", "", "", "grok");
                self.agent()
                    .with_db(move |conn| store::create(conn, &row))
                    .await
                    .unwrap_or_else(|error| panic!("{error:?}"))
            }

            /// Sends a message; the turn runs on its own.
            async fn send(&self, chat: i64) -> Response {
                let request = StreamRequest {
                    content: "rewrite the plan".into(),
                    ..StreamRequest::default()
                };
                let prepared = prepare(self.agent(), 1, chat, request)
                    .await
                    .unwrap_or_else(|error| panic!("{error:?}"));
                start(self.agent().clone(), 1, prepared).await
            }

            /// Waits until the agent has been sent `method`.
            async fn sent(&self, method: &str) {
                for _ in 0..200 {
                    if self.lines("seen").iter().any(|line| line == method) {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                panic!("the agent got no {method}")
            }

            fn lines(&self, file: &str) -> Vec<String> {
                let path: PathBuf = Path::new(self.dir.path()).join(file);
                let text = std::fs::read_to_string(path).unwrap_or_default();
                text.lines().map(str::to_owned).collect()
            }

            /// How the chat's `turn`th turn ended, once it has.
            async fn end(&self, chat: i64, turn: usize) -> (TurnEndReason, String) {
                for _ in 0..200 {
                    let events = log::read_session(self.agent(), chat)
                        .await
                        .unwrap_or_default();
                    let mut ends = events.into_iter().filter_map(|event| match event.body {
                        EventBody::TurnEnd { reason, error, .. } => Some((reason, error)),
                        _ => None,
                    });
                    // The chat takes its next message once the turn has let go of it.
                    if let Some(end) = ends.nth(turn - 1)
                        && self.agent().hold_turn(chat).is_some()
                    {
                        return end;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                panic!("turn {turn} did not end")
            }
        }

        /// Lets this time go by at once.
        async fn pass(time: Duration) {
            tokio::time::pause();
            tokio::time::sleep(time).await;
            tokio::time::resume();
        }

        #[tokio::test]
        async fn a_stop_while_the_agent_starts_keeps_the_prompt_from_it() {
            let chats = Chats::new(
                r#"
            initialize) sleep 1; say '"result":{"protocolVersion":1,"agentCapabilities":{}}' ;;"#,
            );
            let chat = chats.chat().await;
            let _response = chats.send(chat).await;
            assert!(chats.agent().cancel_turn(chat), "no turn to stop");
            assert_eq!(chats.end(chat, 1).await.0, TurnEndReason::Cancelled);
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let seen = chats.lines("seen");
            assert!(!seen.contains(&"session/prompt".to_owned()), "{seen:?}");
            // The chat goes on with the next message.
            let _response = chats.send(chat).await;
            assert_eq!(chats.end(chat, 2).await.0, TurnEndReason::Completed);
        }

        #[tokio::test]
        async fn an_agent_that_does_not_start_holds_no_other_chat() {
            let chats = Chats::new("\n            initialize) ;;");
            let (silent, other) = (chats.chat().await, chats.chat().await);
            let _response = chats.send(silent).await;
            chats.sent("initialize").await;
            let forget = chats.agent().external().forget(other);
            assert!(
                tokio::time::timeout(Duration::from_secs(2), forget)
                    .await
                    .is_ok()
            );
        }

        #[tokio::test]
        async fn an_agent_that_does_not_start_ends_the_turn() {
            let chats = Chats::new("\n            initialize) ;;");
            let chat = chats.chat().await;
            let _response = chats.send(chat).await;
            chats.sent("initialize").await;
            pass(Duration::from_secs(300)).await;
            let (reason, error) = chats.end(chat, 1).await;
            assert_eq!(reason, TurnEndReason::Failed);
            assert!(error.contains("did not start within"), "{error}");
        }

        #[tokio::test]
        async fn an_agent_that_does_not_stop_is_started_anew_with_its_conversation() {
            let chats = Chats::new(
                r#"
            session/prompt) [ -e hung ] && say '"result":{"stopReason":"end_turn"}'; touch hung ;;"#,
            );
            let chat = chats.chat().await;
            let _response = chats.send(chat).await;
            chats.sent("session/prompt").await;
            assert!(chats.agent().cancel_turn(chat));
            pass(Duration::from_secs(20)).await;
            assert_eq!(chats.end(chat, 1).await.0, TurnEndReason::Cancelled);
            assert_eq!(chats.lines("starts").len(), 1);
            let _response = chats.send(chat).await;
            assert_eq!(chats.end(chat, 2).await.0, TurnEndReason::Completed);
            assert_eq!(chats.lines("starts").len(), 2);
            assert!(chats.lines("seen").contains(&"session/load".to_owned()));
        }

        #[tokio::test]
        async fn a_conversation_that_cannot_be_reopened_is_kept_and_the_chat_says_so() {
            let chats = Chats::new(
                r#"
            session/load) [ -e back ] && say '"result":{}' || say '"error":{"code":-32603,"message":"busy"}' ;;"#,
            );
            let chat = chats.chat().await;
            let _response = chats.send(chat).await;
            assert_eq!(chats.end(chat, 1).await.0, TurnEndReason::Completed);
            // As after a new start of Kition.
            chats.agent().external().forget(chat).await;
            let _response = chats.send(chat).await;
            let (reason, error) = chats.end(chat, 2).await;
            assert_eq!(reason, TurnEndReason::Failed);
            assert!(
                error.contains("could not reopen this chat's conversation: busy"),
                "{error}"
            );
            std::fs::write(chats.dir.path().join("back"), "").unwrap_or_else(|e| panic!("{e}"));
            let _response = chats.send(chat).await;
            assert_eq!(chats.end(chat, 3).await.0, TurnEndReason::Completed);
            let seen = chats.lines("seen");
            let count = |method: &str| seen.iter().filter(|line| *line == method).count();
            assert_eq!((count("session/new"), count("session/prompt")), (1, 2));
        }

        #[tokio::test]
        async fn a_conversation_the_agent_never_had_a_message_of_is_opened_anew() {
            let chats = Chats::new(
                r#"
            session/load) say '"error":{"code":-32603,"message":"no such session"}' ;;
            session/prompt) if [ -e asked ]; then say '"result":{"stopReason":"end_turn"}'
                else touch asked; say '"error":{"code":-32603,"message":"no model"}'; fi ;;"#,
            );
            let chat = chats.chat().await;
            let _response = chats.send(chat).await;
            assert_eq!(chats.end(chat, 1).await.0, TurnEndReason::Failed);
            chats.agent().external().forget(chat).await;
            let _response = chats.send(chat).await;
            assert_eq!(chats.end(chat, 2).await.0, TurnEndReason::Completed);
        }

        #[tokio::test]
        async fn a_conversation_whose_first_message_failed_is_kept_once_it_has_one() {
            let chats = Chats::new(
                r#"
            session/prompt) [ -e asked ] && say '"result":{"stopReason":"end_turn"}' || say '"error":{"code":-32603,"message":"no model"}'; touch asked ;;"#,
            );
            let chat = chats.chat().await;
            let mut kept = Vec::new();
            for turn in [1, 2] {
                let _response = chats.send(chat).await;
                chats.end(chat, turn).await;
                // The row is written after the turn's end is in the log.
                pass(Duration::from_secs(1)).await;
                let row = chats
                    .agent()
                    .with_db(move |conn| store::find_session(conn, chat, 1))
                    .await
                    .unwrap_or_else(|error| panic!("{error:?}"));
                kept.push(row.map(|row| row.agent_session_id).unwrap_or_default());
            }
            assert_eq!(kept, ["", "s1"]);
        }

        #[tokio::test]
        async fn a_chat_left_in_the_middle_of_a_turn_can_be_reopened() {
            let chats = Chats::new("\n            session/prompt) ;;");
            let chat = chats.chat().await;
            let _response = chats.send(chat).await;
            chats.sent("session/prompt").await;
            let row = chats
                .agent()
                .with_db(move |conn| store::find_session(conn, chat, 1))
                .await
                .unwrap_or_else(|error| panic!("{error:?}"));
            assert_eq!(row.map(|row| row.agent_session_id), Some("s1".into()));
            chats.agent().cancel_turn(chat);
        }
    }
}
