//! Mirroring of agent state into the workspace folder, so a workspace carries
//! its agent sessions with it.

pub mod state;

use std::sync::Arc;
use std::time::Duration;

use kition_core::AppResult;
use tokio::sync::Notify;

pub use state::{MIRRORED_TABLES, StateMirror};

/// Delay that coalesces bursts of row changes into one export.
const MIRROR_DEBOUNCE: Duration = Duration::from_millis(200);

/// Imports workspace state into the database, exports the merged state, and
/// keeps mirroring changes to mirrored tables. Unreadable state is logged
/// and skipped so a damaged file never blocks startup.
pub fn start_mirroring(mirror: StateMirror) -> AppResult<()> {
    if let Err(err) = mirror.import_agent_state() {
        tracing::warn!(error = %err, "agent state import failed");
    }
    mirror.export()?;
    let notify = Arc::new(Notify::new());
    let signal = notify.clone();
    mirror.db.on_table_change(move |table| {
        if MIRRORED_TABLES.contains(&table) {
            signal.notify_one();
        }
    });
    tokio::spawn(async move {
        loop {
            notify.notified().await;
            tokio::time::sleep(MIRROR_DEBOUNCE).await;
            let mirror = mirror.clone();
            let result = tokio::task::spawn_blocking(move || mirror.export()).await;
            match result {
                Ok(Err(err)) => tracing::warn!(error = %err, "workspace state mirroring failed"),
                Err(err) => tracing::warn!(error = %err, "workspace state mirroring task failed"),
                Ok(Ok(())) => {}
            }
        }
    });
    Ok(())
}
