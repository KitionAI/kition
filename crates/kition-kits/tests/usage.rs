// Copied from kition-sdk crates/kition-kits/tests/usage.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! How `kition-kits-mcp` is started.

/// It keeps no store and picks no folder of its own, so it does not start without `--workspace`,
/// where `kition mcp` serves the folder it starts in.
#[test]
fn the_server_needs_its_workspace_named() {
    let folder = tempfile::tempdir().unwrap();
    let mut server = std::process::Command::new(env!("CARGO_BIN_EXE_kition-kits-mcp"));
    let output = server.current_dir(folder.path()).stdin(std::process::Stdio::null()).output().unwrap();
    assert!(!output.status.success() && String::from_utf8_lossy(&output.stderr).contains("--workspace must name a folder"));
}
