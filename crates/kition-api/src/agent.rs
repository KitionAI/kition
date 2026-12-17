//! Builds the workspace agent and the hooks it needs from other features:
//! desktop hooks.

use std::sync::Arc;

use kition_agent::{Agent, AgentConfig, HookDispatch, KitionMcp};

use crate::app::Deps;

/// Kition's kit tools over MCP on this launch's loopback port, for external
/// agents; none when the port is picked at bind time.
fn kition_mcp(deps: &Deps) -> Option<KitionMcp> {
    (deps.config.http_port > 0).then(|| KitionMcp {
        url: format!(
            "http://127.0.0.1:{}{}/mcp/kits",
            deps.config.http_port, deps.config.api_prefix
        ),
        token: deps.config.api_token.clone(),
    })
}

pub fn build(deps: &Deps) -> Agent {
    let runner = deps.hook_runner();
    let hooks: HookDispatch = Arc::new(move |user_id, name, tool_name, stage, _status| {
        runner.dispatch(
            user_id,
            kition_desktop::HookEvent {
                name: name.to_owned(),
                tool_name: tool_name.to_owned(),
                stage: stage.to_owned(),
            },
        );
    });
    let agent = Agent::new(AgentConfig {
        db: deps.db.clone(),
        engine: deps.ai.clone(),
        workspace_dir: deps.workspace_dir.clone().unwrap_or_default(),
        upload_dir: deps.upload_dir.clone(),
        policy_path: kition_agent::execpolicy::default_path(),
        hooks: Some(hooks),
        mcp_path: kition_agent::mcp::default_path(),
        kits: Some(deps.kits.clone()),
        kition_mcp: kition_mcp(deps),
        agent_logs: std::path::Path::new(&deps.config.sqlite_path)
            .parent()
            .map(|dir| dir.join("logs").join("agents")),
    });
    let background = agent.clone();
    tokio::spawn(async move {
        if let Err(error) = background.mcp().reload().await {
            tracing::warn!(error = %error, "failed to load MCP servers");
        }
    });
    agent
}
