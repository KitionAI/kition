//! Agents the user installed on this computer: Codex through its App
//! Server, Gemini (through Antigravity) and Grok over the Agent Client
//! Protocol. Each runs its own
//! loop and tools under its own sign-in; Kition starts it, shows its turn
//! in the session log, and answers its permission requests with the
//! user's decision.

pub mod acp;
pub mod codex;
pub mod guide;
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

/// What a connection check found (`agent-agents.schema.json#/$defs/check`).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Check {
    pub ok: bool,
    /// The model the agent reported, for chat agents.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// What `--version` printed, for terminal agents.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// Why the check failed, in words the person can act on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    pub elapsed_ms: u64,
}

/// How long a connection check may take.
const CHECK_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

/// Starts `spec`'s agent, opens a session (or an ephemeral Codex thread)
/// without sending a prompt, and stops it: no model request is made. A
/// terminal agent is checked with `--version`.
pub async fn check(spec: &AgentSpec, cwd: &std::path::Path) -> Check {
    let started = std::time::Instant::now();
    let outcome = tokio::time::timeout(CHECK_WAIT, check_once(spec, cwd)).await;
    let mut check = match outcome {
        Ok(Ok(check)) => check,
        Ok(Err(message)) => Check {
            message,
            ..Check::default()
        },
        Err(_) => Check {
            message: format!(
                "{} did not answer within {} seconds.",
                spec.name,
                CHECK_WAIT.as_secs()
            ),
            ..Check::default()
        },
    };
    check.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    check
}

/// What `program` answers to `--version`.
async fn ask_version(program: &std::path::Path) -> std::io::Result<std::process::Output> {
    let mut command = tokio::process::Command::new(program);
    command
        .arg("--version")
        .envs(locate::agent_env())
        .kill_on_drop(true);
    // Kition has no console on Windows: a program of the command line would open a window of its own.
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.output().await
}

/// How long an agent's start waits for its version.
const VERSION_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The version of the installed `program`; `None` when it does not say one in time.
pub(crate) async fn version(program: &std::path::Path) -> Option<terminal::Version> {
    let answer = tokio::time::timeout(VERSION_WAIT, ask_version(program)).await;
    terminal::version_in(&String::from_utf8_lossy(&answer.ok()?.ok()?.stdout))
}

async fn check_once(spec: &AgentSpec, cwd: &std::path::Path) -> Result<Check, String> {
    let program = locate::find(spec.program).ok_or_else(|| {
        format!(
            "{} is not installed on this computer. Install it from {}.",
            spec.name, spec.install_url
        )
    })?;
    if spec.protocol == Protocol::Terminal {
        let output = ask_version(&program)
            .await
            .map_err(|error| format!("could not start {}: {error}", program.display()))?;
        let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        return Ok(Check {
            ok: output.status.success(),
            version,
            message: if output.status.success() {
                String::new()
            } else {
                String::from_utf8_lossy(&output.stderr).trim().to_owned()
            },
            ..Check::default()
        });
    }
    let args: Vec<String> = spec.args.iter().map(|arg| (*arg).to_owned()).collect();
    let (conn, incoming) =
        rpc::Connection::spawn(&program, &args, cwd, &locate::agent_env(), None)?;
    let model = match spec.protocol {
        Protocol::Acp => {
            let session = acp::AcpSession::open(
                conn,
                incoming,
                acp::OpenOptions {
                    id: spec.id,
                    name: spec.name,
                    sign_in: spec.sign_in,
                    cwd,
                    mcp_servers: serde_json::json!([]),
                    resume: None,
                    instructions: "",
                },
            )
            .await?;
            session.close();
            session.model.clone()
        }
        Protocol::AppServer => {
            let session = codex::CodexSession::open(
                conn,
                incoming,
                codex::OpenOptions {
                    cwd,
                    mcp: None,
                    context_url: None,
                    resume: None,
                    ephemeral: true,
                    kits: Vec::new(),
                },
            )
            .await?;
            session.close();
            session.model.clone()
        }
        Protocol::Terminal => String::new(),
    };
    Ok(Check {
        ok: true,
        model,
        ..Check::default()
    })
}

/// Whether `agent` names Kition Agent (the empty value of older sessions
/// included).
pub fn is_builtin(agent: &str) -> bool {
    matches!(agent.trim(), "" | "kition")
}

/// What a chat says when its agent cannot go on with its conversation. The
/// chat keeps the agent's id of it, so its next message tries again.
fn cannot_reopen(name: &str, reason: &str) -> String {
    format!(
        "{name} could not reopen this chat's conversation: {}. Your message was not sent. Send it again to try once more, or start a new chat; {name} knows nothing of this one there.",
        reason.trim_end_matches('.')
    )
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

    /// Whether the agent has a message of the conversation, so that there is one to reopen.
    pub fn has_begun(&self) -> bool {
        match self {
            Self::Acp(session) => &session.begun,
            Self::Codex(session) => &session.begun,
        }
        .load(std::sync::atomic::Ordering::Relaxed)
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
    /// The document open in Kition beside each terminal session, as the
    /// window reports it (`crate::context`).
    documents: Mutex<HashMap<i64, String>>,
    /// The turn each terminal session's kit writes are logged in, and the
    /// terminal whose exit ends it (`crate::terminals`).
    terminal_turns: Mutex<HashMap<i64, TerminalTurn>>,
    dir: Option<PathBuf>,
    /// Programs that stand in for the installed ones, and folders for those the environment names.
    #[cfg(test)]
    stand_ins: Mutex<HashMap<String, PathBuf>>,
}

/// The open turn of a terminal session in its log: the kit writes its agent
/// made since the terminal started, ended when that terminal exits.
pub(crate) struct TerminalTurn {
    pub turn: u32,
    pub terminal: std::sync::Weak<terminal::Terminal>,
}

impl External {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            ..Self::default()
        }
    }

    /// The absolute path of an agent's `program`, if it is installed.
    pub(crate) fn find(&self, program: &str) -> Option<PathBuf> {
        #[cfg(test)]
        if let Some(path) = self
            .stand_ins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(program)
        {
            return Some(path.clone());
        }
        locate::find(program)
    }

    /// The folder that the environment names `name`.
    pub(crate) fn folder(&self, name: &str) -> Option<PathBuf> {
        #[cfg(test)]
        if let Some(path) = self
            .stand_ins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
        {
            return Some(path.clone());
        }
        std::env::var_os(name).map(PathBuf::from)
    }

    #[cfg(all(test, unix))]
    pub(crate) fn stand_in(&self, program: &str, path: PathBuf) {
        self.stand_ins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(program.to_owned(), path);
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

    /// Records the document open beside the session; empty when none is.
    pub fn set_document(&self, session_id: i64, path: &str) {
        self.documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session_id, path.trim().to_owned());
    }

    /// The document open beside the session, if the window reported one.
    pub fn document(&self, session_id: i64) -> Option<String> {
        self.documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&session_id)
            .filter(|path| !path.is_empty())
            .cloned()
    }

    /// The open turns of terminal sessions.
    pub(crate) fn terminal_turns(&self) -> &Mutex<HashMap<i64, TerminalTurn>> {
        &self.terminal_turns
    }

    /// Stops a session's agent process.
    pub async fn forget(&self, session_id: i64) {
        self.drop_waits(session_id);
        self.documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&session_id);
        self.terminal_turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&session_id);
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
    async fn a_missing_agent_fails_its_check_with_where_to_install_it() {
        let missing = AgentSpec {
            id: "nobody",
            name: "Nobody",
            program: "kition-test-no-such-agent",
            protocol: Protocol::Acp,
            args: &[],
            sign_in: "",
            install_url: "https://example.invalid/install",
        };
        let check = check(&missing, std::path::Path::new("/")).await;
        assert!(!check.ok);
        assert!(
            check.message.contains("https://example.invalid/install"),
            "{}",
            check.message
        );
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../contracts/runtime/agent-agents.schema.json"
        ))
        .unwrap_or_else(|error| panic!("{error}"));
        let mut schema = schema;
        schema["$ref"] = serde_json::json!("#/$defs/check");
        let validator =
            jsonschema::validator_for(&schema).unwrap_or_else(|error| panic!("{error}"));
        assert!(validator.is_valid(&serde_json::to_value(&check).unwrap_or_default()));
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
