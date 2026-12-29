//! Serving the API: as a standalone process, or on a dedicated thread inside
//! the desktop app.

use std::future::IntoFuture;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, Result};
use kition_core::config::AppConfig;
use kition_kits_http::Saves;
use kition_workspacestorage::{StateMirror, last_look};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::app;

/// The runtime the API is served on. Its workers have the stack that the kits' own executables give
/// theirs: a tool call outgrows Tokio's default in an unoptimized build, which ends the process.
pub fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .thread_stack_size(kition_kits::WORKER_STACK)
        .thread_name("kition-runtime-worker")
        .enable_all()
        .build()
}

/// Serves until Ctrl-C or SIGTERM. Used by the standalone binary.
pub async fn run(config: AppConfig) -> Result<()> {
    let (router, listener, chats, saves) = prepare(config).await?;
    tracing::info!(addr = %listener.local_addr()?, "http server listening");
    let served = serve(listener, router, &saves, shutdown_signal()).await;
    // The process ends whether or not the last look came to all of it.
    let _ = tokio::time::timeout(LEAVE_GRACE, leave(chats)).await;
    served.context("http server")
}

/// What was done with the chats a moment ago goes into the workspace before the runtime stops,
/// which is also how a workspace is left for another.
async fn leave(chats: Option<StateMirror>) {
    if let Some(chats) = chats {
        last_look(chats).await;
    }
}

/// How long the standalone process waits for the last look at the chats.
const LEAVE_GRACE: Duration = Duration::from_secs(3);

/// How long in-flight requests get to finish once shutdown starts. Streams
/// such as the kit bridge never end on their own, so draining is bounded.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// How long a file that is being saved keeps the runtime when it stops: its request may be gone, and
/// what it writes must not be.
const SAVE_GRACE: Duration = Duration::from_secs(10);

/// Serves `router` until `signal` resolves, then drains for at most
/// [`SHUTDOWN_GRACE`], and waits for the saves under way for at most
/// [`SAVE_GRACE`]. Connections still open after that are left to the
/// tokio runtime, which cancels them when it shuts down.
async fn serve(
    listener: TcpListener,
    router: axum::Router,
    saves: &Saves,
    signal: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let (draining_tx, draining_rx) = oneshot::channel::<()>();
    let server = axum::serve(listener, router).with_graceful_shutdown(async move {
        signal.await;
        let _ = draining_tx.send(());
    });
    let deadline = async move {
        match draining_rx.await {
            Ok(()) => tokio::time::sleep(SHUTDOWN_GRACE).await,
            Err(_) => std::future::pending().await,
        }
    };
    let served = tokio::select! {
        served = server.into_future() => served,
        () = deadline => {
            tracing::warn!("stopped with requests still open after the shutdown grace period");
            Ok(())
        }
    };
    if !saves.end(SAVE_GRACE).await {
        tracing::error!("stopped while a file was being saved: it may keep its earlier content");
    }
    served
}

async fn prepare(
    config: AppConfig,
) -> Result<(axum::Router, TcpListener, Option<StateMirror>, Saves)> {
    let port = u16::try_from(config.http_port).context("http port out of range")?;
    let deps = tokio::task::spawn_blocking(move || app::build_deps(config))
        .await
        .context("startup task failed")?
        .map_err(|err| anyhow::anyhow!("bootstrap app error: {err}"))?;
    let router = app::router(&deps);
    // Loopback only: the API is for the programs of this computer, and only with the launch's token.
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
        .await
        .with_context(|| format!("listen on 127.0.0.1:{port}"))?;
    Ok((router, listener, deps.chats, deps.saves))
}

/// A runtime serving on its own thread and tokio runtime. Stopping it also
/// ends every background task it started.
pub struct RunningServer {
    pub addr: SocketAddr,
    saves: Saves,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RunningServer {
    /// Waits until this runtime saves no file, for at most `limit`; whether it came to that.
    pub async fn saves_end(&self, limit: Duration) -> bool {
        self.saves.end(limit).await
    }

    /// Stops serving and waits for the runtime thread to finish: nothing of it writes any more.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Starts the runtime on a dedicated thread and returns once it is
/// listening, or with the startup error.
pub fn start(config: AppConfig) -> Result<RunningServer> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(SocketAddr, Saves)>>();
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("kition-runtime".into())
        .spawn(move || {
            let runtime = match runtime() {
                Ok(runtime) => runtime,
                Err(err) => {
                    let _ = ready_tx.send(Err(err.into()));
                    return;
                }
            };
            runtime.block_on(async move {
                let (router, listener, chats, saves) = match prepare(config).await {
                    Ok(prepared) => prepared,
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                        return;
                    }
                };
                let addr = match listener.local_addr() {
                    Ok(addr) => addr,
                    Err(err) => {
                        let _ = ready_tx.send(Err(err.into()));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok((addr, saves.clone())));
                let served = serve(listener, router, &saves, async {
                    let _ = stop_rx.await;
                })
                .await;
                leave(chats).await;
                if let Err(err) = served {
                    tracing::error!(error = %err, "http server stopped");
                }
            });
            // Dropping the runtime cancels schedulers and other background tasks.
            runtime.shutdown_timeout(std::time::Duration::from_secs(3));
        })
        .context("start runtime thread")?;
    let (addr, saves) = ready_rx
        .recv()
        .context("runtime thread exited during startup")??;
    Ok(RunningServer {
        addr,
        saves,
        stop: Some(stop_tx),
        thread: Some(thread),
    })
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    /// Nobody tells the runtime what another connection does to the database, so only the look
    /// before it stops can have brought the chat into the workspace.
    #[test]
    fn stopping_brings_what_was_just_done_into_the_workspace() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let server = start(AppConfig {
            name: "test".into(),
            api_prefix: "/api/v1".into(),
            portal_base_url: "https://kition.ai".into(),
            sqlite_path: path("data/test.db"),
            upload_dir: path("uploads"),
            workspace_dir: path("workspace"),
            ..AppConfig::default()
        })?;
        // The look at start is over by then.
        std::thread::sleep(Duration::from_secs(1));
        let workspace = dir.path().join("workspace");
        let chat = kition_store::rows::AgentSession {
            user_id: 1,
            title: "Plan".into(),
            chat_id: "0123456789abcdef0123456789abcdef".into(),
            workspace_id: kition_workspace::workspace_id_in(&workspace).unwrap_or_default(),
            pinned: true,
            pinned_at: 5,
            ..Default::default()
        };
        let folder = workspace.join(".kition/agents").join(&chat.chat_id);
        {
            let db = kition_store::Db::open(&path("data/test.db"))?;
            let conn = db.conn()?;
            kition_store::rows::insert(&conn, &chat)?;
        }
        assert!(!folder.exists(), "no look came to it");
        server.stop();
        assert!(folder.is_dir());
        Ok(())
    }

    /// The worker is tried in a process of its own: a stack that is too small ends the process, and
    /// CI gives this one's threads a larger one.
    #[test]
    fn a_worker_has_the_stack_a_kits_tool_call_takes() -> Result<()> {
        const ALONE: &str = "KITION_TEST_WORKER_STACK";
        if std::env::var_os(ALONE).is_some() {
            let calls = runtime()?.block_on(async { tokio::spawn(async { deep(384) }).await })?;
            assert_eq!(calls, 384);
            return Ok(());
        }
        let ran = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "server::tests::a_worker_has_the_stack_a_kits_tool_call_takes",
            ])
            .env(ALONE, "1")
            .env_remove("RUST_MIN_STACK")
            .output()?;
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(
            ran.status.success() && said.contains("1 passed"),
            "{said}{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        Ok(())
    }

    /// Calls itself `calls` times, each with 8 KiB on the stack: 384 are 3 MiB, over Tokio's 2.
    fn deep(calls: usize) -> usize {
        let room = [1_u8; 8 * 1024];
        let room = std::hint::black_box(&room);
        if calls == 0 {
            return 0;
        }
        deep(calls - 1) + usize::from(room[0])
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stopping_does_not_wait_for_streams_that_never_end() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let router = axum::Router::new().route(
            "/stream",
            axum::routing::get(|| async {
                axum::body::Body::from_stream(tokio_stream::pending::<
                    Result<axum::body::Bytes, std::io::Error>,
                >())
            }),
        );
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            serve(listener, router, &Saves::default(), async {
                let _ = stop_rx.await;
            })
            .await
        });
        let client = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
            let mut stream = std::net::TcpStream::connect(addr)?;
            stream.write_all(b"GET /stream HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")?;
            let mut head = [0; 12];
            stream.read_exact(&mut head)?;
            Ok((stream, head))
        })
        .await??;
        assert_eq!(&client.1, b"HTTP/1.1 200");

        let _ = stop_tx.send(());
        tokio::time::timeout(SHUTDOWN_GRACE * 3, server)
            .await
            .context("the server kept waiting for an endless stream")???;
        Ok(())
    }
}
