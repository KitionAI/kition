//! Kition Desktop runs one runtime for each of its windows, all in one process.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use kition_api::RunningServer;
use kition_core::config::AppConfig;
use reqwest::{Client, StatusCode};

const NOTE: &str = "art/plan.kmock";
const LONG: Duration = Duration::from_secs(10);

/// A runtime on `folder`, with the workspace and the data of its own there and `token`.
fn started(folder: &Path, token: &str) -> Result<RunningServer> {
    let path = |name: &str| folder.join(name).to_string_lossy().into_owned();
    std::fs::create_dir_all(folder.join("workspace/art"))?;
    std::fs::write(folder.join("workspace").join(NOTE), "original")?;
    let kit = serde_json::json!({
        "khp": "1.0", "id": "kit.mock", "name": "mock", "version": "0.1.0", "license": "Apache-2.0",
        "formats": [{ "id": "mock", "extensions": ["kmock"], "role": "edit" }],
        "agent": { "prefix": "mock" },
        "headless": { "executable": "kition-mock", "protocol": "kition-kit/1" },
    });
    kition_api::start(AppConfig {
        name: "test".into(),
        api_prefix: "/api/v1".into(),
        portal_base_url: "https://kition.ai".into(),
        api_token: token.into(),
        sqlite_path: path("data/test.db"),
        upload_dir: path("uploads"),
        workspace_dir: path("workspace"),
        kit_manifests: vec![kit.to_string()],
        ..AppConfig::default()
    })
}

async fn save(
    http: &Client,
    server: &RunningServer,
    token: &str,
    text: &str,
) -> Result<StatusCode> {
    let address = format!(
        "http://{}/api/v1/kits/files?path={NOTE}&document={NOTE}",
        server.addr
    );
    let request = http.put(address).header("kition-token", token);
    Ok(request.body(text.to_owned()).send().await?.status())
}

fn note(folder: &Path) -> String {
    std::fs::read_to_string(folder.join("workspace").join(NOTE)).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_runtimes_of_one_process_share_nothing() -> Result<()> {
    let (one, two) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let (first, second) = (started(one.path(), "one")?, started(two.path(), "two")?);
    let http = Client::builder().no_proxy().build()?;

    // Each takes its own token only, and writes in its own workspace, whatever the file is called.
    ensure!(save(&http, &first, "two", "wrong").await? == StatusCode::UNAUTHORIZED);
    ensure!(save(&http, &second, "one", "wrong").await? == StatusCode::UNAUTHORIZED);
    ensure!(
        save(&http, &first, "one", "from the first")
            .await?
            .is_success()
    );
    ensure!(
        save(&http, &second, "two", "from the second")
            .await?
            .is_success()
    );
    ensure!(note(one.path()) == "from the first" && note(two.path()) == "from the second");

    // A save of the second that takes its time: its last step waits for this lock.
    let recorded = std::fs::read_dir(two.path().join("workspace/.kition/data"))?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.join("originals.json").is_file())
        .context("the first save recorded nothing")?;
    let lock = std::path::PathBuf::from(format!("{}.originals.lock", recorded.display()));
    std::fs::write(&lock, "")?;
    let mut saving = Box::pin(save(&http, &second, "two", "slowly"));
    let started = Instant::now();
    while note(two.path()) != "slowly" {
        ensure!(started.elapsed() < LONG, "the save did not begin");
        tokio::select! {
            answered = &mut saving => anyhow::bail!("answered before its end: {answered:?}"),
            () = tokio::time::sleep(Duration::from_millis(5)) => {}
        }
    }
    ensure!(!second.saves().end(Duration::ZERO).await);

    // The first has nothing to wait for, and the second goes on without it.
    ensure!(first.saves().end(Duration::ZERO).await);
    let stopped = Instant::now();
    tokio::task::spawn_blocking(move || first.stop()).await?;
    ensure!(stopped.elapsed() < LONG, "it waited for the other's save");
    std::fs::remove_file(&lock)?;
    ensure!(saving.as_mut().await?.is_success());
    drop(saving);
    ensure!(second.saves().end(LONG).await);
    ensure!(save(&http, &second, "two", "after it").await?.is_success());
    ensure!(note(two.path()) == "after it");
    tokio::task::spawn_blocking(move || second.stop()).await?;
    Ok(())
}
