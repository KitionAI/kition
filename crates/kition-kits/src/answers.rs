// Copied from kition-sdk crates/kition-kits/src/answers.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! How a server on standard input and output writes what it answers ([`crate::serve`], [`crate::mcp`],
//! and `kition mcp` where it relays).

use std::future::Future;
use std::io::{Error, ErrorKind, Result};
use std::time::Duration;

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

/// How long a client whose input has ended may take nothing of what is written to it.
const UNREAD: Duration = Duration::from_secs(5);

/// What is written at once: a client that takes this much within [`UNREAD`] still reads.
const PART: usize = 1 << 16;

/// Writes `messages` to a client, each as `line` gives it, until there are no more. While the client's
/// input is open, a client that reads slowly only waits longer. Once it has ended (the sender of
/// `reading` is gone) and the client takes nothing for [`UNREAD`], this fails, and what the calls still
/// answer goes nowhere: they end, and the work they leave is saved.
pub async fn write<W: AsyncWrite + Unpin, T>(
    mut writer: W,
    mut messages: mpsc::Receiver<T>,
    reading: watch::Receiver<()>,
    line: impl Fn(T) -> Vec<u8>,
) -> Result<()> {
    while let Some(message) = messages.recv().await {
        let line = line(message);
        for part in line.chunks(PART) {
            taken(&reading, writer.write_all(part)).await?;
        }
        taken(&reading, writer.flush()).await?;
    }
    Ok(())
}

async fn taken(reading: &watch::Receiver<()>, written: impl Future<Output = Result<()>>) -> Result<()> {
    let mut reading = reading.clone();
    let unread = async move {
        while reading.changed().await.is_ok() {}
        tokio::time::sleep(UNREAD).await;
    };
    tokio::select! {
        written = written => written,
        () = unread => Err(Error::new(ErrorKind::TimedOut, "the client reads no answers any more")),
    }
}
