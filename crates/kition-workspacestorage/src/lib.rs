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

/// How long the last look may take before the log says that it does.
const LAST_LOOK: Duration = Duration::from_secs(3);

/// Brings the chats of other computers in now, so that the first list has them, and goes on
/// looking at the workspace's chats: at once, after every change to a mirrored table, and every
/// minute for what other computers did. A look that fails is logged, once for each reason; the
/// next one tries again.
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
        let mut said = String::new();
        loop {
            tokio::select! {
                () = notify.notified() => tokio::time::sleep(MIRROR_DEBOUNCE).await,
                () = tokio::time::sleep(LOOK_EVERY) => {}
            }
            let mirror = mirror.clone();
            match tokio::task::spawn_blocking(move || mirror.look()).await {
                Ok(Ok(())) => said.clear(),
                Ok(Err(error)) => {
                    let why = error.to_string();
                    if why != said {
                        tracing::warn!(%error, "the workspace's chats could not be looked at");
                        said = why;
                    }
                }
                Err(error) => tracing::warn!(%error, "looking at the workspace's chats failed"),
            }
        }
    });
}

/// The last look before Kition stops or leaves the workspace: it writes what was done since the
/// one before, a deletion above all, for the folder may never be opened again. It is over only when
/// nothing writes there any more, however long that takes: another runtime may open the workspace
/// then. Who cannot wait that long (a process that ends) stops waiting for it; what it did not come
/// to, the next start of the workspace does.
pub async fn last_look(mirror: StateMirror) {
    let mut look = tokio::task::spawn_blocking(move || mirror.look());
    let looked = match tokio::time::timeout(LAST_LOOK, &mut look).await {
        Ok(looked) => looked,
        Err(_) => {
            tracing::warn!("the last look at the workspace's chats takes long");
            look.await
        }
    };
    match looked {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(%error, "the workspace's chats could not be looked at before Kition stops");
        }
        Err(error) => tracing::warn!(%error, "looking at the workspace's chats failed"),
    }
}
