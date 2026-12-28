//! The workspace agent: chat sessions, the streamed agent turn, and the
//! tools it can use on the workspace, data tables, the web, and the
//! user's shell.

mod attachments;
pub mod catalog;
mod context;
pub use context::{SHOW as OPEN_DOCUMENT_TOOL, unseen_opener};
pub mod execpolicy;
pub mod external;
mod fuzzy;
mod git;
mod log;
pub mod mcp;
mod model;
mod prompts;
mod providers;
mod reads;
mod routes;
mod run;
mod session;
mod sources;
pub mod store;
mod stream;
mod terminals;
mod text;
mod tools;
mod turn;
mod workspace;

pub use routes::{AgentState, router};
pub use run::{Agent, AgentConfig, KitionMcp, TurnGuard};
pub use tools::web::{ImageAsset, ImageFetchError, MAX_IMAGE_BYTES, fetch_image};
