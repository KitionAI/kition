// Copied from kition-sdk crates/kition-kit-mock/src/lib.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The mock kit for the tests of other crates: its manifest and its program. A crate that starts the kit in
//! its tests has this one among its dev-dependencies, wherever this one comes from. The kit itself is the
//! program (`main.rs`).

use std::io::{Error, Result};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};

use serde_json::Value;

/// The kit's manifest (`kit.json`).
pub const MANIFEST: &str = include_str!("../kit.json");

/// The kit's program, built by the cargo that runs the test, so a test never starts a stale one or goes
/// without it. A process asks cargo once.
pub fn program() -> Result<PathBuf> {
    static BUILT: Mutex<Option<PathBuf>> = Mutex::new(None);
    let mut built = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(program) = &*built {
        return Ok(program.clone());
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        // By its own manifest: a program that has this crate as a dependency cannot build it by name.
        .args(["build", "--quiet", "--message-format=json", "--bins", "--manifest-path", concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")])
        .stderr(Stdio::inherit())
        .output()?;
    let messages = String::from_utf8_lossy(&output.stdout);
    let program = messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
        .filter(|_| output.status.success())
        .ok_or_else(|| Error::other(format!("cargo did not build {}: {}", env!("CARGO_PKG_NAME"), output.status)))?;
    Ok(built.insert(program).clone())
}
