// Copied from kition-sdk crates/kition-kits/src/lib.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Kition's kits: each found from its KHP manifest (`definitions.rs`) with its headless executable,
//! which speaks the Kit Process Protocol. A manager starts them on demand for one workspace and gives
//! the agent its own connection to them; the KHP agent tools (`tools.rs`) and the kits' MCP server
//! (`mcp.rs`, `kition-kits-mcp`) are built on it. Kition and `kition gateway` serve it over HTTP in `kition-kits-http`;
//! a host in another language runs it as `kition-kits serve` (`serve.rs`, the Kits Service API).

pub mod answers;
pub mod bridge;
pub mod cli;
pub mod control;
pub mod definitions;
mod document_data;
pub mod drafts;
pub mod manager;
pub mod mcp;
mod originals;
pub mod outline;
pub mod resources;
pub mod serve;
pub mod supply;
pub mod template_store;
pub mod tools;

pub use bridge::{Bridge, LiveChange, LiveDocument};

/// A worker thread's stack in the runtimes the kits' executables start: a tool call goes through
/// many nested async calls whose frames, in an unoptimized build, outgrow Tokio's default.
pub const WORKER_STACK: usize = 8 * 1024 * 1024;

/// The multi-threaded runtime `kition-kits` and `kition-kits-mcp` run on, with `WORKER_STACK`.
pub fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread().thread_stack_size(WORKER_STACK).enable_all().build()
}

/// What [`set_version`] set.
static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Names the version of the program that serves the kits, such as `kition`'s, to the clients and
/// kits it speaks with. Without it they are told this crate's. The first call stands.
pub fn set_version(version: &str) {
    let _ = VERSION.set(version.to_owned());
}

pub(crate) fn version() -> &'static str {
    VERSION.get().map_or(env!("CARGO_PKG_VERSION"), String::as_str)
}

/// Ends the runtime of a server on standard input and output, whose work is done. An answer that its
/// client does not take is still being written by a thread that nothing can stop, so it is not waited for.
pub fn end(runtime: tokio::runtime::Runtime) {
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
}
pub use manager::{
    Caller, DocumentView, ExecuteView, ExpectedVersion, FileWrite, FindProgram, KitAgent, KitDefinition, KitError, KitExport, KitManager, KitSources,
    OpenUnseen, PASSWORD_VARIABLE, PreviewRequest, RefuseFile, SavedFile, TemplateRequest,
};
