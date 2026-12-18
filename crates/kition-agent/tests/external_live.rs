//! Opens a real session (or Codex thread) with each installed external agent; sends no
//! prompt, so no model request is made. Ignored by default: it needs the
//! agents installed and signed in. Run with
//! `cargo test -p kition-agent --test external_live -- --ignored`.

use kition_agent::external::{AGENTS, Protocol, acp, codex, guide, locate, rpc};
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
            // A terminal agent needs a person at its terminal.
            Protocol::Terminal => continue,
            Protocol::Acp => {
                let session = acp::AcpSession::open(
                    conn,
                    incoming,
                    acp::OpenOptions {
                        id: spec.id,
                        name: spec.name,
                        sign_in: spec.sign_in,
                        cwd: cwd.path(),
                        mcp_servers: json!([]),
                        resume: None,
                        // The agent must take Kition's instructions with its session.
                        instructions: &guide::instructions(&[], guide::Channel::Chat),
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
                        context_url: None,
                        resume: None,
                        ephemeral: true,
                        kits: Vec::new(),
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

/// Starts each installed terminal agent in a pseudo-terminal and waits for
/// its first screen; types nothing, so no model request is made.
#[tokio::test]
#[ignore = "needs the terminal agents installed"]
async fn every_installed_terminal_agent_draws_its_first_screen() {
    use kition_agent::external::terminal::{Launch, Terminal};
    let cwd = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    for spec in AGENTS
        .iter()
        .filter(|spec| spec.protocol == Protocol::Terminal)
    {
        let Some(program) = locate::find(spec.program) else {
            eprintln!("{}: not installed", spec.name);
            continue;
        };
        let terminal = Terminal::start(Launch {
            program: &program,
            args: kition_agent::external::terminal::args(
                spec.id,
                None,
                None,
                None,
                &guide::instructions(&[], guide::Channel::Terminal),
            ),
            cwd: cwd.path(),
            env: locate::agent_env(),
            cols: 100,
            rows: 30,
        })
        .unwrap_or_else(|error| panic!("{}: {error}", spec.name));
        let mut watch = terminal.watch();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut bytes = 0;
        while tokio::time::Instant::now() < deadline && bytes < 200 {
            let _ =
                tokio::time::timeout(std::time::Duration::from_millis(500), watch.changed()).await;
            bytes = terminal.after(0).iter().map(|chunk| chunk.data.len()).sum();
        }
        eprintln!(
            "{}: {bytes} bytes of screen, exited {:?}",
            spec.name,
            terminal.exited()
        );
        assert!(bytes >= 200, "{} drew nothing", spec.name);
        assert_eq!(terminal.exited(), None, "{} exited", spec.name);
        terminal.kill();
    }
}

/// The Settings check of every installed agent passes; no prompt is sent.
#[tokio::test]
#[ignore = "needs the external agents installed and signed in"]
async fn every_installed_agent_passes_its_check() {
    let cwd = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    for spec in AGENTS {
        if locate::find(spec.program).is_none() {
            continue;
        }
        let check = kition_agent::external::check(spec, cwd.path()).await;
        eprintln!("{}: {check:?}", spec.name);
        assert!(check.ok, "{}: {}", spec.name, check.message);
    }
}
