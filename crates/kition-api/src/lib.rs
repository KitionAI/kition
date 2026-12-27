//! The Kition runtime: the local HTTP API behind the desktop app.

mod agent;
mod app;
mod apps;
mod command;
mod kit_images;
mod kit_programs;
mod kit_resources;
mod server;
mod system;

pub use apps::{BroughtCommand, CommandState, register_command};
pub use command::{KitionCommand, PATIENCE as COMMAND_PATIENCE};
pub use kit_resources::{KitPackages, default_home as kition_home, register_kit_packages};
pub use kition_kits_http::saves_end;
pub use server::{RunningServer, run, runtime, start};
