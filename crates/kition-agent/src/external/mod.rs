//! Agents the user installed on this computer: Codex through its App
//! Server, Gemini (through Antigravity) and Grok over the Agent Client
//! Protocol. Each runs its own
//! loop and tools under its own sign-in; Kition starts it, shows its turn
//! in the session log, and answers its permission requests with the
//! user's decision.

pub mod acp;
pub mod codex;
pub mod locate;
pub mod rpc;
pub mod terminal;
pub mod turn;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use tokio::sync::oneshot;

/// How Kition talks to an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// The Agent Client Protocol, version 1.
    Acp,
    /// Codex's App Server.
    AppServer,
    /// The agent's own command line in a terminal.
    Terminal,
}

impl Protocol {
    /// The `kind` of the agent list.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Acp => "acp",
            Self::AppServer => "app-server",
            Self::Terminal => "terminal",
        }
    }
}

/// One agent Kition can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentSpec {
    /// The session's `agent` value.
    pub id: &'static str,
    pub name: &'static str,
    pub program: &'static str,
    pub protocol: Protocol,
    /// The arguments that start its server on stdio.
    pub args: &'static [&'static str],
    /// The command that signs the user in, run in a terminal.
    pub sign_in: &'static str,
    pub install_url: &'static str,
}

/// The agents Kition drives, in menu order.
pub const AGENTS: &[AgentSpec] = &[
    AgentSpec {
        id: "codex",
        name: "Codex",
        program: "codex",
        protocol: Protocol::AppServer,
        args: &["app-server"],
        sign_in: "codex login",
        install_url: "https://developers.openai.com/codex/cli",
    },
    AgentSpec {
        id: "codex-terminal",
        name: "Codex (terminal)",
        program: "codex",
        protocol: Protocol::Terminal,
        args: &[],
        sign_in: "codex login",
        install_url: "https://developers.openai.com/codex/cli",
    },
    AgentSpec {
        id: "claude",
        name: "Claude Code",
        program: "claude",
        protocol: Protocol::Terminal,
        args: &[],
        sign_in: "claude",
        install_url: "https://code.claude.com/docs/en/setup",
    },
    AgentSpec {
        id: "gemini",
        name: "Gemini",
        program: "agy",
        protocol: Protocol::Acp,
        args: &["acp"],
        sign_in: "agy",
        install_url: "https://antigravity.google/docs/cli/",
    },
    AgentSpec {
        id: "grok",
        name: "Grok",
        program: "grok",
        protocol: Protocol::Acp,
        args: &["agent", "stdio"],
        sign_in: "grok login",
        install_url: "https://docs.grok.com/build/cli/",
    },
];

/// The spec of the agent `id`.
pub fn spec(id: &str) -> Option<&'static AgentSpec> {
    AGENTS.iter().find(|agent| agent.id == id)
}

/// What `GET /agent/agents` reports about one agent.
#[derive(Debug, Clone, Serialize)]
pub struct AgentStatus {
    pub id: &'static str,
    pub name: &'static str,
    /// `builtin` (Kition Agent on the configured models), `acp` or
    /// `app-server` (Codex).
    pub kind: &'static str,
    pub installed: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub sign_in: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub install_url: &'static str,
}

/// Kition Agent and every external agent, with whether it is installed.
pub fn statuses() -> Vec<AgentStatus> {
    let mut items = vec![AgentStatus {
        id: "kition",
        name: "Kition Agent",
        kind: "builtin",
        installed: true,
        path: String::new(),
        sign_in: "",
        install_url: "",
    }];
    items.extend(AGENTS.iter().map(|agent| {
        let path = locate::find(agent.program);
        AgentStatus {
            id: agent.id,
            name: agent.name,
            kind: agent.protocol.kind(),
            installed: path.is_some(),
            path: path
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            sign_in: agent.sign_in,
            install_url: agent.install_url,
        }
    }));
    items
}

/// Whether `agent` names Kition Agent (the empty value of older sessions
/// included).
pub fn is_builtin(agent: &str) -> bool {
    matches!(agent.trim(), "" | "kition")
}

/// A running agent with its session open.
pub enum LiveAgent {
    Acp(acp::AcpSession),
    Codex(codex::CodexSession),
}

impl LiveAgent {
    /// The agent's own session (ACP) or thread (Codex) id.
    pub fn id(&self) -> &str {
        match self {
            Self::Acp(session) => &session.id,
            Self::Codex(session) => &session.id,
        }
    }

    pub fn is_alive(&self) -> bool {
        match self {
            Self::Acp(session) => session.is_alive(),
            Self::Codex(session) => session.is_alive(),
        }
    }

    pub fn close(&self) {
        match self {
            Self::Acp(session) => session.close(),
            Self::Codex(session) => session.close(),
        }
    }

    /// Runs one turn; returns how it ended and the agent's reply text.
    pub async fn run_turn(
        &self,
        io: &turn::TurnIo,
        message: kition_harness::events::QueuedMessage,
    ) -> (kition_harness::events::TurnEndReason, String) {
        match self {
            Self::Acp(session) => acp::run_turn(session, io, message).await,
            Self::Codex(session) => codex::run_turn(session, io, message).await,
        }
    }
}

/// The live connections and the permission requests waiting for the user.
#[derive(Default)]
pub struct External {
    sessions: tokio::sync::Mutex<HashMap<i64, Arc<LiveAgent>>>,
    terminals: Mutex<HashMap<i64, Arc<terminal::Terminal>>>,
    approvals: Mutex<HashMap<(i64, String), oneshot::Sender<String>>>,
    dir: Option<PathBuf>,
}

impl External {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            ..Self::default()
        }
    }

    /// The folder agents' stderr is appended to.
    pub fn log_dir(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join("logs"))
    }

    /// External agents' own folder, where Claude Code's MCP config is.
    pub fn dir(&self) -> Option<&std::path::Path> {
        self.dir.as_deref()
    }

    pub(crate) fn sessions(&self) -> &tokio::sync::Mutex<HashMap<i64, Arc<LiveAgent>>> {
        &self.sessions
    }

    /// Waits for the user's answer to `call_id`; `None` when the wait was
    /// dropped (the session was stopped or deleted).
    pub(crate) fn ask(&self, session_id: i64, call_id: &str) -> oneshot::Receiver<String> {
        let (sender, receiver) = oneshot::channel();
        self.approvals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((session_id, call_id.to_owned()), sender);
        receiver
    }

    /// Delivers the user's answer; false when nothing waits for it.
    pub fn answer(&self, session_id: i64, call_id: &str, option_id: &str) -> bool {
        let waiter = self
            .approvals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(session_id, call_id.to_owned()));
        waiter.is_some_and(|waiter| waiter.send(option_id.to_owned()).is_ok())
    }

    /// Drops every wait of a session, so its pending requests settle as
    /// cancelled.
    pub(crate) fn drop_waits(&self, session_id: i64) {
        self.approvals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(id, _), _| *id != session_id);
    }

    /// The session's terminal, if one was started.
    pub fn terminal(&self, session_id: i64) -> Option<Arc<terminal::Terminal>> {
        self.terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&session_id)
            .cloned()
    }

    /// Keeps a started terminal, stopping the one it replaces.
    pub fn set_terminal(&self, session_id: i64, terminal: Arc<terminal::Terminal>) {
        let old = self
            .terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session_id, terminal);
        if let Some(old) = old {
            old.kill();
        }
    }

    /// Stops a session's agent process.
    pub async fn forget(&self, session_id: i64) {
        self.drop_waits(session_id);
        let terminal = self
            .terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&session_id);
        if let Some(terminal) = terminal {
            terminal.kill();
        }
        // Its MCP config held the session's token, now revoked.
        if let Some(dir) = self.dir() {
            let _ = std::fs::remove_file(terminal::claude_config_path(dir, session_id));
        }
        if let Some(session) = self.sessions.lock().await.remove(&session_id) {
            session.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kition_comes_first_and_every_agent_has_a_program() {
        let items = statuses();
        assert_eq!(items[0].id, "kition");
        assert!(items[0].installed);
        assert_eq!(items.len(), AGENTS.len() + 1);
        assert_eq!(spec("gemini").map(|agent| agent.program), Some("agy"));
        assert_eq!(
            spec("codex").map(|agent| agent.protocol),
            Some(Protocol::AppServer)
        );
        assert_eq!(
            spec("claude").map(|agent| agent.protocol),
            Some(Protocol::Terminal)
        );
        assert!(spec("cursor").is_none());
        assert!(is_builtin("") && is_builtin("kition") && !is_builtin("grok"));
    }

    #[test]
    fn the_agent_list_follows_its_contract() {
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../contracts/runtime/agent-agents.schema.json"
        ))
        .unwrap_or_else(|error| panic!("{error}"));
        let validator =
            jsonschema::validator_for(&schema).unwrap_or_else(|error| panic!("{error}"));
        let page = serde_json::json!({ "items": statuses() });
        let errors: Vec<String> = validator
            .iter_errors(&page)
            .map(|error| format!("{error} at {}", error.instance_path()))
            .collect();
        assert!(errors.is_empty(), "{}", errors.join("; "));
        let ids: Vec<&str> = schema["$defs"]["agentId"]["enum"]
            .as_array()
            .map(|ids| ids.iter().filter_map(serde_json::Value::as_str).collect())
            .unwrap_or_default();
        let listed: Vec<&str> = statuses().iter().map(|status| status.id).collect();
        assert_eq!(ids, listed);
    }

    #[tokio::test]
    async fn an_answer_reaches_its_waiter_once() {
        let external = External::default();
        let receiver = external.ask(1, "c1");
        assert!(!external.answer(2, "c1", "allow"));
        assert!(external.answer(1, "c1", "allow"));
        assert_eq!(receiver.await.ok().as_deref(), Some("allow"));
        assert!(!external.answer(1, "c1", "allow"));
    }

    #[tokio::test]
    async fn dropped_waits_settle_as_closed() {
        let external = External::default();
        let receiver = external.ask(3, "c1");
        external.drop_waits(3);
        assert!(receiver.await.is_err());
    }
}
