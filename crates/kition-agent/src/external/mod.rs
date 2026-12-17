//! Agents the user installed on this computer (Grok, Gemini through
//! Antigravity), driven over the Agent Client Protocol. Each runs its own
//! loop and tools under its own sign-in; Kition starts it, shows its turn
//! in the session log, and answers its permission requests with the
//! user's decision.

pub mod acp;
pub mod locate;
pub mod rpc;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use tokio::sync::oneshot;

/// One agent Kition can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentSpec {
    /// The session's `agent` value.
    pub id: &'static str,
    pub name: &'static str,
    pub program: &'static str,
    /// The arguments that start its ACP server on stdio.
    pub args: &'static [&'static str],
    /// The command that signs the user in, run in a terminal.
    pub sign_in: &'static str,
    pub install_url: &'static str,
}

/// The agents Kition drives over ACP, in menu order.
pub const AGENTS: &[AgentSpec] = &[
    AgentSpec {
        id: "gemini",
        name: "Gemini",
        program: "agy",
        args: &["acp"],
        sign_in: "agy",
        install_url: "https://antigravity.google/docs/cli/",
    },
    AgentSpec {
        id: "grok",
        name: "Grok",
        program: "grok",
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
    /// `builtin` (Kition Agent on the configured models) or `acp`.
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
            kind: "acp",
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

/// The live connections and the permission requests waiting for the user.
#[derive(Default)]
pub struct External {
    sessions: tokio::sync::Mutex<HashMap<i64, Arc<acp::AcpSession>>>,
    approvals: Mutex<HashMap<(i64, String), oneshot::Sender<String>>>,
    logs: Option<PathBuf>,
}

impl External {
    pub fn new(logs: Option<PathBuf>) -> Self {
        Self {
            logs,
            ..Self::default()
        }
    }

    /// The folder agents' stderr is appended to.
    pub fn log_dir(&self) -> Option<&std::path::Path> {
        self.logs.as_deref()
    }

    pub(crate) fn sessions(&self) -> &tokio::sync::Mutex<HashMap<i64, Arc<acp::AcpSession>>> {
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

    /// Stops a session's agent process.
    pub async fn forget(&self, session_id: i64) {
        self.drop_waits(session_id);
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
        assert!(spec("claude").is_none());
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
