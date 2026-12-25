//! The Kition runtime: the local HTTP API behind the desktop app.

mod agent;
mod app;
mod kit_images;
mod kit_resources;
mod server;
mod system;

pub use kit_resources::{KitPackages, register_kit_packages};
pub use server::{RunningServer, run, start};
