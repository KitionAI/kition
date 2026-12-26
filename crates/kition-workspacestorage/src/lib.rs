//! Mirroring of agent state into the workspace folder, so a workspace carries
//! its chats with it (`state` says how).

pub mod files;
pub mod history;
pub mod state;

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;

pub use state::{MIRRORED_TABLES, StateMirror};

/// Delay that coalesces bursts of row changes into one look.
const MIRROR_DEBOUNCE: Duration = Duration::from_millis(200);

/// How long what another computer did may go unseen.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// Brings the chats of other computers in now, so that the first list has them, and goes on
/// looking at the workspace's chats: at once, after every change to a mirrored table, and every
/// minute for what other computers did. A look that fails is logged; the next one tries again.
pub fn start_mirroring(mirror: StateMirror) {
    let notify = Arc::new(Notify::new());
    let signal = notify.clone();
    mirror.db.on_table_change(move |table| {
        if MIRRORED_TABLES.contains(&table) {
            signal.notify_one();
        }
    });
    if let Err(error) = mirror.look_for_news() {
        tracing::warn!(%error, "the workspace's chats could not be looked at");
    }
    notify.notify_one();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = notify.notified() => tokio::time::sleep(MIRROR_DEBOUNCE).await,
                () = tokio::time::sleep(LOOK_EVERY) => {}
            }
            let mirror = mirror.clone();
            match tokio::task::spawn_blocking(move || mirror.look()).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::warn!(%error, "the workspace's chats could not be looked at");
                }
                Err(error) => tracing::warn!(%error, "looking at the workspace's chats failed"),
            }
        }
    });
}
