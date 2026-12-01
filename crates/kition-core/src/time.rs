//! Timestamps.
//!
//! Every instant the runtime stores or returns is a Unix timestamp in
//! milliseconds (`i64`): SQLite columns, HTTP JSON, and files the runtime
//! writes.
//! The clock and the layouts live in `kition-time`, which builds without the
//! runtime (for `wasm32` table documents); this module re-exports them.

pub use kition_time::{Millis, now_millis, to_rfc3339};
