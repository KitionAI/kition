//! Opens a real session (or Codex thread) with each installed external agent; sends no
//! prompt, so no model request is made. Ignored by default: it needs the
//! agents installed and signed in. Run with
//! `cargo test -p kition-agent --test external_live -- --ignored`.

use kition_agent::external::{AGENTS, Protocol, acp, codex, locate, rpc};
use serde_json::json;

#[tokio::test]
#[ignore = "needs the external agents installed and signed in"]
async fn every_installed_agent_opens_a_session() {
    let cwd = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    for spec in AGENTS {
        let Some(program) = locate::find(spec.program) else {
            eprintln!("{}: not installed", spec.name);
            continue;
        };
        let args: Vec<String> = spec.args.iter().map(|arg| (*arg).to_owned()).collect();
        let (conn, incoming) =
            rpc::Connection::spawn(&program, &args, cwd.path(), &locate::agent_env(), None)
                .unwrap_or_else(|error| panic!("{error}"));
        let (id, model) = match spec.protocol {
            Protocol::Acp => {
                let session = acp::AcpSession::open(
                    conn,
                    incoming,
                    acp::OpenOptions {
                        name: spec.name,
                        sign_in: spec.sign_in,
                        cwd: cwd.path(),
                        mcp_servers: json!([]),
                        resume: None,
                    },
                )
                .await
                .unwrap_or_else(|error| panic!("{}: {error}", spec.name));
                session.close();
                (session.id.clone(), session.model.clone())
            }
            Protocol::AppServer => {
                let session = codex::CodexSession::open(
                    conn,
                    incoming,
                    codex::OpenOptions {
                        cwd: cwd.path(),
                        mcp: None,
                        resume: None,
                    },
                )
                .await
                .unwrap_or_else(|error| panic!("{}: {error}", spec.name));
                session.close();
                (session.id.clone(), session.model.clone())
            }
        };
        assert!(!id.is_empty(), "{}", spec.name);
        eprintln!("{}: session {id} on {model}", spec.name);
    }
}
