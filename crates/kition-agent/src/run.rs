//! Shared agent state and the context of one streamed turn.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use kition_ai::engine::{Engine, MessagePart, RuntimeModel};
use kition_core::AppResult;
use kition_harness::cancel::Cancel;
use kition_harness::driver::LiveSink;
use kition_harness::events::{PresentedFile, TodoItem};
use kition_store::Db;
use rusqlite::Connection;
use serde_json::Value;

use crate::execpolicy::Policy;
use crate::sources::LocalSource;
use crate::stream::Emitter;
use crate::workspace::Workspace;

pub struct AgentConfig {
    pub db: Db,
    pub engine: Engine,
    pub workspace_dir: PathBuf,
    pub upload_dir: PathBuf,
    pub policy_path: Option<PathBuf>,
    pub mcp_path: Option<PathBuf>,
    /// Kits the agent can drive, such as the photo editor.
    pub kits: Option<kition_kits::KitManager>,
    /// Kition's tools as an MCP server, offered to external agents.
    pub kition_mcp: Option<KitionMcp>,
    /// External agents' folder: their stderr under `logs/`, and the MCP
    /// config Claude Code reads.
    pub agent_dir: Option<PathBuf>,
}

/// Kition's MCP endpoint on this launch: its URL, the route path the
/// gate checks, and where the per-session tokens for it are issued.
#[derive(Clone)]
pub struct KitionMcp {
    pub url: String,
    pub path: String,
    pub tokens: kition_http::gate::ScopedTokens,
}

/// Kition's MCP endpoints and a token valid there, for one session alone:
/// the kit tools at `url`, the same tools at `kits_url`, where the session's
/// kit writes are logged (a terminal agent's, `crate::terminals::kits_mcp`),
/// the session's context server at `context_url` (`crate::context`), and
/// where its terminal agent says which conversation it is in at
/// `conversation_url` (`crate::terminals::conversation`).
pub(crate) struct McpAccess {
    pub url: String,
    pub kits_url: String,
    pub context_url: String,
    pub conversation_url: String,
    pub token: String,
}

impl KitionMcp {
    /// The API prefix the kit tools' path starts with (`/api/v1`).
    fn prefix(&self) -> &str {
        self.path
            .strip_suffix("/mcp/kits")
            .unwrap_or_else(|| self.path.trim_end_matches('/'))
    }

    /// The path of session `session_id`'s context server.
    fn context_path(&self, session_id: i64) -> String {
        format!("{}/agent/sessions/{session_id}/mcp", self.prefix())
    }

    /// The path of session `session_id`'s own kit tools.
    fn kits_path(&self, session_id: i64) -> String {
        format!("{}/agent/sessions/{session_id}/mcp/kits", self.prefix())
    }

    /// The path session `session_id`'s terminal agent says its conversation at.
    fn conversation_path(&self, session_id: i64) -> String {
        format!(
            "{}/agent/sessions/{session_id}/terminal/conversation",
            self.prefix()
        )
    }

    /// The URL of `path` on this launch's origin.
    fn url_of(&self, path: &str) -> String {
        let origin = self.url.strip_suffix(&self.path).unwrap_or(&self.url);
        format!("{origin}{path}")
    }

    /// The URL of session `session_id`'s context server.
    fn context_url(&self, session_id: i64) -> String {
        self.url_of(&self.context_path(session_id))
    }
}

struct Inner {
    db: Db,
    engine: Engine,
    workspace: Workspace,
    upload_dir: PathBuf,
    policy: RwLock<Policy>,
    mcp: crate::mcp::Manager,
    kits: Option<kition_kits::KitManager>,
    /// One lock per session for its turns; session ids are unique only
    /// within this agent's database.
    turns: SessionLocks,
    /// The last assistant-stream revision of each session, so frames stay
    /// dense across the turns of a session for as long as this process
    /// runs.
    stream_revisions: Mutex<HashMap<i64, Arc<AtomicU64>>>,
    /// The running turn of each session, so `POST .../cancel` can stop it.
    cancels: Mutex<HashMap<i64, Cancel>>,
    external: crate::external::External,
    kition_mcp: Option<KitionMcp>,
    /// The MCP token of each session with an external agent.
    mcp_tokens: Mutex<HashMap<i64, String>>,
    /// What each session's tools last read of a file.
    reads: crate::reads::Reads,
    web: reqwest::Client,
}

/// The agent's long-lived state. Cheap to clone.
#[derive(Clone)]
pub struct Agent {
    inner: Arc<Inner>,
}

impl Agent {
    /// The agent over `config`.
    pub fn new(config: AgentConfig) -> Self {
        Self {
            inner: Arc::new(Inner {
                db: config.db,
                engine: config.engine,
                workspace: Workspace::new(config.workspace_dir),
                upload_dir: config.upload_dir,
                policy: RwLock::new(Policy::load(config.policy_path)),
                mcp: crate::mcp::Manager::new(config.mcp_path),
                kits: config.kits,
                turns: SessionLocks::default(),
                stream_revisions: Mutex::default(),
                cancels: Mutex::default(),
                external: crate::external::External::new(config.agent_dir),
                kition_mcp: config.kition_mcp,
                mcp_tokens: Mutex::default(),
                reads: crate::reads::Reads::default(),
                web: kition_ai::public_web::CLIENT.clone(),
            }),
        }
    }

    pub fn db(&self) -> &Db {
        &self.inner.db
    }

    pub fn engine(&self) -> &Engine {
        &self.inner.engine
    }

    pub fn workspace(&self) -> &Workspace {
        &self.inner.workspace
    }

    pub fn upload_dir(&self) -> &std::path::Path {
        &self.inner.upload_dir
    }

    /// The HTTP client for public web reads: redirects are left to the caller so each hop can be
    /// checked, and a connection goes to the address that was checked.
    pub fn web(&self) -> &reqwest::Client {
        &self.inner.web
    }

    pub fn kits(&self) -> Option<&kition_kits::KitManager> {
        self.inner.kits.as_ref()
    }

    /// The session's turn guard, or `None` while another turn of it runs. From here on
    /// `cancel_turn` stops the turn, also before its agent has started.
    pub fn hold_turn(&self, session_id: i64) -> Option<TurnGuard> {
        let lock = hold(&self.inner.turns, session_id)?;
        let cancel = Cancel::default();
        Some(TurnGuard {
            _tracked: self.track_cancel(session_id, &cancel),
            cancel,
            _lock: lock,
        })
    }

    pub fn mcp(&self) -> &crate::mcp::Manager {
        &self.inner.mcp
    }

    pub fn policy(&self) -> std::sync::RwLockReadGuard<'_, Policy> {
        self.inner
            .policy
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn policy_mut(&self) -> std::sync::RwLockWriteGuard<'_, Policy> {
        self.inner
            .policy
            .write()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn reads(&self) -> &crate::reads::Reads {
        &self.inner.reads
    }

    pub(crate) fn external(&self) -> &crate::external::External {
        &self.inner.external
    }

    /// Kition's MCP endpoints with the session's own token, issued on first
    /// use and revoked when the session is deleted. The token opens those
    /// endpoints only (`kition_http::gate::ScopedTokens`).
    pub(crate) fn mcp_access(&self, session_id: i64) -> Option<McpAccess> {
        let mcp = self.inner.kition_mcp.as_ref()?;
        let token = self
            .inner
            .mcp_tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(session_id)
            .or_insert_with(|| {
                let context = mcp.context_path(session_id);
                let kits = mcp.kits_path(session_id);
                let conversation = mcp.conversation_path(session_id);
                mcp.tokens.issue_all(&[
                    (http::Method::POST, &mcp.path),
                    (http::Method::POST, &kits),
                    (http::Method::POST, &context),
                    (http::Method::POST, &conversation),
                ])
            })
            .clone();
        Some(McpAccess {
            url: mcp.url.clone(),
            kits_url: mcp.url_of(&mcp.kits_path(session_id)),
            context_url: mcp.context_url(session_id),
            conversation_url: mcp.url_of(&mcp.conversation_path(session_id)),
            token,
        })
    }

    /// Registers the running turn's cancel flag; the returned guard
    /// unregisters it.
    fn track_cancel(&self, session_id: i64, cancel: &Cancel) -> CancelGuard {
        self.inner
            .cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session_id, cancel.clone());
        CancelGuard {
            agent: self.clone(),
            session_id,
        }
    }

    /// Stops the session's running turn; false when none runs.
    pub fn cancel_turn(&self, session_id: i64) -> bool {
        let cancel = self
            .inner
            .cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&session_id)
            .cloned();
        cancel.map(|cancel| cancel.cancel()).is_some()
    }

    /// The assistant-stream revision counter of a session.
    pub fn stream_revision(&self, session_id: i64) -> Arc<AtomicU64> {
        self.inner
            .stream_revisions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(session_id)
            .or_default()
            .clone()
    }

    /// Drops what this process keeps for a deleted session: what it read,
    /// its stream revision counter and its turn lock, unless a turn still
    /// holds it.
    pub(crate) fn forget_session(&self, session_id: i64) {
        self.inner.reads.forget(session_id);
        let token = self
            .inner
            .mcp_tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&session_id);
        if let (Some(token), Some(mcp)) = (token, self.inner.kition_mcp.as_ref()) {
            mcp.tokens.revoke(&token);
        }
        self.inner
            .stream_revisions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&session_id);
        let mut turns = self
            .inner
            .turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if turns
            .get(&session_id)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            turns.remove(&session_id);
        }
    }

    /// Runs blocking database work off the async executor.
    pub async fn with_db<T, F>(&self, work: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> AppResult<T> + Send + 'static,
    {
        self.inner.db.run(move |conn| work(conn)).await
    }
}

/// Unregisters a turn's cancel flag when the turn ends.
struct CancelGuard {
    agent: Agent,
    session_id: i64,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        self.agent
            .inner
            .cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.session_id);
    }
}

/// One lock per session, so two turns of a session never interleave their
/// log appends. Each `Agent` owns one: session ids are only unique within
/// its database.
type SessionLocks = Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>;

/// The session's lock. Entries nobody holds are pruned on the next lookup.
fn session_lock(locks: &SessionLocks, session_id: i64) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = locks.lock().unwrap_or_else(PoisonError::into_inner);
    locks.retain(|id, lock| *id == session_id || Arc::strong_count(lock) > 1);
    locks.entry(session_id).or_default().clone()
}

/// What a second turn of a session hears while the first is running.
pub(crate) const BUSY: &str =
    "This session is still answering. Wait for the reply or stop it first.";

/// Whether a turn of this session is running.
#[cfg(test)]
fn is_busy(locks: &SessionLocks, session_id: i64) -> bool {
    session_lock(locks, session_id).try_lock().is_err()
}

/// Held by one turn (or image request) of a session from the
/// request's busy check to its last frame.
pub struct TurnGuard {
    /// Set when the person stops the turn.
    pub(crate) cancel: Cancel,
    // Before the lock: dropped after it, it would take the next turn's flag away.
    _tracked: CancelGuard,
    _lock: SessionLock,
}

type SessionLock = tokio::sync::OwnedMutexGuard<()>;

/// The session's lock, or `None` while another turn holds it.
fn hold(locks: &SessionLocks, session_id: i64) -> Option<SessionLock> {
    session_lock(locks, session_id).try_lock_owned().ok()
}

/// The permission mode a turn runs with.
pub fn permission_for_execution_mode(mode: &str) -> &'static str {
    match mode {
        "research" | "preview" => crate::catalog::READ_ONLY,
        _ => crate::catalog::WORKSPACE_WRITE,
    }
}

/// Everything one streamed turn needs.
pub struct Run {
    pub agent: Agent,
    /// The request's response; closed when the client goes away.
    pub emitter: Emitter,
    /// Where the turn's durable events and assistant-stream frames go.
    pub live: LiveSink,
    pub user_id: i64,
    pub session_id: i64,
    pub active_document_path: String,
    pub execution_mode: String,
    /// `live` or `draft`: whether kit tools edit the open document or a draft of it by default.
    pub kit_edit_mode: String,
    pub pane: String,
    pub model: RuntimeModel,
    /// The provider route the model is reached through: logged as the
    /// provider of each reply and retry.
    pub provider_route: String,
    pub prompt: String,
    pub attachments: Vec<crate::attachments::Attachment>,
    pub local_sources: Vec<LocalSource>,
    /// A command the user approved once for this turn.
    pub approved_command: Mutex<Option<String>>,
    pub language: String,
    /// Who sent the turn's message, as the `user/message` source kind:
    /// `user`, `approval`, or `context-action`.
    pub source: &'static str,
    /// The inbox id of the turn's message.
    pub message_id: String,
}

impl Run {
    pub fn workspace(&self) -> &Workspace {
        self.agent.workspace()
    }

    pub fn permission(&self) -> &'static str {
        permission_for_execution_mode(&self.execution_mode)
    }

    /// What this session's tools last read of each file.
    pub fn reads(&self) -> crate::reads::SessionReads<'_> {
        self.agent.reads().of(self.session_id)
    }

    /// Takes the one-time approval when it covers `command`.
    pub fn consume_approval(&self, command: &str) -> bool {
        let mut approved = self
            .approved_command
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if approved.as_deref() == Some(command.trim()) {
            *approved = None;
            return true;
        }
        false
    }
}

/// A tool's result for the model and the session log.
#[derive(Debug, Clone, Default)]
pub struct ToolOutput {
    pub summary: String,
    pub output: Value,
    /// `await_shell_approval` pauses the turn for the user.
    pub interrupt: Option<&'static str>,
    /// Content shown to the model on its next turn, such as an image.
    pub follow_up: Vec<MessagePart>,
    /// Files the call hands to the user, logged as `deliverables/presented`.
    pub deliverables: Vec<PresentedFile>,
    /// The agent's whole todo list when the call rewrote it, logged as
    /// `todo/write`.
    pub todos: Option<Vec<TodoItem>>,
}

/// A file a tool hands to the user.
pub fn delivered(path: &str, description: &str) -> PresentedFile {
    PresentedFile {
        path: path.to_owned(),
        description: description.to_owned(),
    }
}

impl ToolOutput {
    pub fn new(summary: impl Into<String>, output: Value) -> Self {
        Self {
            summary: summary.into(),
            output,
            ..Self::default()
        }
    }
}

/// A failed tool call; `output` is kept for the model when present.
#[derive(Debug, Clone, Default)]
pub struct ToolError {
    pub message: String,
    pub summary: String,
    pub output: Option<Value>,
}

impl<T: Into<String>> From<T> for ToolError {
    fn from(message: T) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }
}

pub type ToolResult = Result<ToolOutput, ToolError>;

/// Truncates to `max` characters, appending an ellipsis.
pub fn truncate_chars(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

/// Reads a string field of a JSON object, trimmed.
pub fn text_field(input: &Value, key: &str) -> String {
    input
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

pub fn int_field(input: &Value, key: &str) -> i64 {
    match input.get(key) {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

pub fn bool_field(input: &Value, key: &str) -> bool {
    input.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn string_list(input: &Value, key: &str) -> Vec<String> {
    input
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_session_gets_its_own_mcp_token_until_it_is_deleted() {
        let dirs: Vec<tempfile::TempDir> = (0..2)
            .map(|_| tempfile::tempdir().unwrap_or_else(|error| panic!("{error}")))
            .collect();
        let tokens = kition_http::gate::ScopedTokens::default();
        let agent = Agent::new(AgentConfig {
            db: Db::open_in_memory().unwrap_or_else(|error| panic!("{error}")),
            engine: Engine::new(dirs[0].path().to_path_buf(), None),
            workspace_dir: dirs[1].path().to_path_buf(),
            upload_dir: dirs[0].path().to_path_buf(),
            policy_path: None,
            mcp_path: None,
            kits: None,
            kition_mcp: Some(KitionMcp {
                url: "http://127.0.0.1:5/api/v1/mcp/kits".into(),
                path: "/api/v1/mcp/kits".into(),
                tokens: tokens.clone(),
            }),
            agent_dir: None,
        });
        let first = agent
            .mcp_access(1)
            .map(|access| access.token)
            .unwrap_or_default();
        let again = agent
            .mcp_access(1)
            .map(|access| access.token)
            .unwrap_or_default();
        let other = agent
            .mcp_access(2)
            .map(|access| access.token)
            .unwrap_or_default();
        assert_eq!(first, again);
        assert_ne!(first, other);
        let post = http::Method::POST;
        assert!(tokens.allows(first.as_bytes(), &post, "/api/v1/mcp/kits"));
        assert!(!tokens.allows(first.as_bytes(), &post, "/api/v1/agent/sessions"));
        assert!(tokens.allows(first.as_bytes(), &post, "/api/v1/agent/sessions/1/mcp"));
        assert!(!tokens.allows(first.as_bytes(), &post, "/api/v1/agent/sessions/2/mcp"));
        assert_eq!(
            agent
                .mcp_access(1)
                .map(|access| access.context_url)
                .as_deref(),
            Some("http://127.0.0.1:5/api/v1/agent/sessions/1/mcp")
        );
        // The session's own kit tools, where its terminal agent's writes are logged.
        assert!(tokens.allows(first.as_bytes(), &post, "/api/v1/agent/sessions/1/mcp/kits"));
        assert!(!tokens.allows(first.as_bytes(), &post, "/api/v1/agent/sessions/2/mcp/kits"));
        assert_eq!(
            agent.mcp_access(1).map(|access| access.kits_url).as_deref(),
            Some("http://127.0.0.1:5/api/v1/agent/sessions/1/mcp/kits")
        );
        // Where its terminal agent says which conversation it is in.
        let conversation = "/api/v1/agent/sessions/1/terminal/conversation";
        assert!(tokens.allows(first.as_bytes(), &post, conversation));
        assert!(!tokens.allows(other.as_bytes(), &post, conversation));
        assert!(!tokens.allows(
            first.as_bytes(),
            &post,
            "/api/v1/agent/sessions/1/terminal/input"
        ));
        assert_eq!(
            agent
                .mcp_access(1)
                .map(|access| access.conversation_url)
                .as_deref(),
            Some("http://127.0.0.1:5/api/v1/agent/sessions/1/terminal/conversation")
        );
        agent.forget_session(1);
        assert!(!tokens.allows(first.as_bytes(), &post, "/api/v1/mcp/kits"));
        assert!(tokens.allows(other.as_bytes(), &post, "/api/v1/mcp/kits"));
    }

    #[test]
    fn reads_fields_leniently() {
        let input = json!({ "a": " x ", "n": "4", "f": 2.0, "b": true, "l": ["p", " ", 3] });
        assert_eq!(text_field(&input, "a"), "x");
        assert_eq!(int_field(&input, "n"), 4);
        assert_eq!(int_field(&input, "f"), 2);
        assert!(bool_field(&input, "b"));
        assert_eq!(string_list(&input, "l"), ["p"]);
        assert_eq!(truncate_chars("abcdef", 3), "abc...");
        assert_eq!(truncate_chars("ab", 3), "ab");
    }

    #[tokio::test]
    async fn a_running_turn_marks_its_session_busy() {
        let locks = SessionLocks::default();
        assert!(!is_busy(&locks, 9001));
        let held = session_lock(&locks, 9001).lock_owned().await;
        assert!(is_busy(&locks, 9001));
        assert!(
            !is_busy(&SessionLocks::default(), 9001),
            "another agent's session 9001 is a different session"
        );
        drop(held);
        assert!(!is_busy(&locks, 9001));
    }

    #[tokio::test]
    async fn a_held_turn_guard_keeps_its_session_busy_until_dropped() {
        let locks = SessionLocks::default();
        let guard = hold(&locks, 5).unwrap_or_else(|| panic!("session 5 is free"));
        assert!(is_busy(&locks, 5));
        assert!(hold(&locks, 5).is_none(), "a second turn is refused");
        assert!(!is_busy(&locks, 6));
        drop(guard);
        assert!(!is_busy(&locks, 5));
        assert!(hold(&locks, 5).is_some());
    }

    fn test_agent(dirs: &[tempfile::TempDir]) -> Agent {
        Agent::new(AgentConfig {
            db: Db::open_in_memory().unwrap_or_else(|error| panic!("{error}")),
            engine: Engine::new(dirs[0].path().to_path_buf(), None),
            workspace_dir: dirs[1].path().to_path_buf(),
            upload_dir: dirs[0].path().to_path_buf(),
            policy_path: None,
            mcp_path: None,
            kits: None,
            kition_mcp: None,
            agent_dir: None,
        })
    }

    /// An unused chat goes only while no turn of it runs. A send that had read the row by then, and
    /// not said yet that it is there, would answer a chat that is gone.
    #[tokio::test]
    async fn a_send_has_the_turn_before_it_reads_its_chat() {
        let dirs: Vec<tempfile::TempDir> = (0..2)
            .map(|_| tempfile::tempdir().unwrap_or_else(|error| panic!("{error}")))
            .collect();
        let agent = test_agent(&dirs);
        let request = crate::session::StreamRequest::default();
        let mut send = std::pin::pin!(crate::session::prepare(&agent, 1, 7, request));
        // It comes as far as the database.
        tokio::select! {
            biased;
            _ = &mut send => panic!("the database answers later"),
            () = std::future::ready(()) => {}
        }
        assert!(agent.hold_turn(7).is_none());
        assert!(send.await.is_err(), "there is no chat 7");
        assert!(agent.hold_turn(7).is_some());
    }

    #[test]
    fn a_deleted_session_drops_its_stream_revision_and_lock() {
        let dirs: Vec<tempfile::TempDir> = (0..2)
            .map(|_| tempfile::tempdir().unwrap_or_else(|error| panic!("{error}")))
            .collect();
        let agent = test_agent(&dirs);
        let counter = agent.stream_revision(3);
        counter.store(7, std::sync::atomic::Ordering::SeqCst);
        drop(agent.hold_turn(3));
        let kept = agent.stream_revision(4);
        agent.forget_session(3);
        let revisions = |agent: &Agent| {
            let map = agent
                .inner
                .stream_revisions
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let mut ids: Vec<i64> = map.keys().copied().collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(revisions(&agent), [4]);
        assert!(
            !agent
                .inner
                .turns
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&3)
        );
        assert!(Arc::ptr_eq(&kept, &agent.stream_revision(4)));
        assert_eq!(
            agent
                .stream_revision(3)
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }

    #[test]
    fn a_session_keeps_one_stream_revision_counter() {
        let dirs: Vec<tempfile::TempDir> = (0..2)
            .map(|_| tempfile::tempdir().unwrap_or_else(|error| panic!("{error}")))
            .collect();
        let agent = test_agent(&dirs);
        let first = agent.stream_revision(3);
        first.store(7, std::sync::atomic::Ordering::SeqCst);
        assert!(Arc::ptr_eq(&first, &agent.stream_revision(3)));
        assert_eq!(
            agent
                .stream_revision(4)
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }

    #[test]
    fn turns_of_one_session_share_a_lock() {
        let locks = SessionLocks::default();
        let first = session_lock(&locks, 7);
        let again = session_lock(&locks, 7);
        let other = session_lock(&locks, 8);
        assert!(Arc::ptr_eq(&first, &again));
        assert!(!Arc::ptr_eq(&first, &other));
    }
}
