// Copied from kition-sdk crates/kition-resources/src/lib.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! The files the kits bring that not every document needs (docs/standards/kit-resources.md): fonts,
//! recordings, dictionaries. A kit's package lists them in its lock ([`Lock`], `resources.lock.json`),
//! each with its SHA-256; a machine keeps them once for every kit in one folder, by their kind and
//! named by their content ([`Folder`]); and a host gets one that is not there from where the lock says it is
//! ([`Fetches`], [`Source`]).
//!
//! Nothing here knows what a font is: a file is a path for the engine and people, its kind and a hash
//! for the folder, and the lock's `about` for the engine alone.
//!
//! What the hosts' crates share about reading a file is here as well: its hash, read once for as long as it
//! stays as it is ([`file_hash`]), and reading one without waiting for a pipe in its place ([`open_plain`]).

mod fetches;
mod folder;
mod hashed;
mod lock;
#[cfg(feature = "npm")]
mod npm;
#[cfg(feature = "npm")]
pub mod registry;
mod repository;
mod sound;

pub use fetches::{Brought, Fetches, Given, Source, State};
pub use folder::{Folder, sha256_of};
#[doc(hidden)]
pub use hashed::files_hashed;
pub use hashed::{FileState, file_hash};
pub use lock::{FILE_NAME, FORMAT, Install, License, Lock, LockedFile};
#[cfg(feature = "npm")]
pub use npm::Npm;
pub use repository::{RepositoryFiles, place_beside_program};
pub use sound::{Sound, open_plain, read_plain, read_regular};
