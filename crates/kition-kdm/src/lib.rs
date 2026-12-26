// Copied from kition-sdk crates/kition-kdm/src/lib.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! Kit Data Model (KDM): the typed document model of the Kition kit platform (`KitModel 1.1`).
//!
//! A kit declares its document as a [`Schema`]. A [`KdmState`] holds one copy of a document in a
//! plain object store, changes it only through transactions ([`KdmState::transact`]), each one
//! change on the document's line of changes, and passes its changes to other KDM states of the
//! same session ([`KdmState::export_changes`], [`KdmState::import_changes`]) in order. What a kit
//! writes into a person's file is its content ([`KdmState::content_snapshot`], read back by
//! [`KdmState::load_content`]; data model 7.4); what a host stores is its snapshot
//! ([`KdmState::snapshot`], opened by [`KdmState::load`]).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

pub mod asset;
pub mod batch;
pub mod beat;
mod changes;
pub mod color;
pub mod comment;
pub mod comments_part;
pub mod conformance;
mod content;
mod decimal;
pub mod diff;
mod error;
pub mod file_fork;
pub mod footprint;
mod ids;
mod kdm_state;
pub mod link;
pub mod list;
pub mod live_port;
mod marks;
mod merge;
pub mod music_map;
pub mod named;
mod origin;
mod overlay;
pub mod projection;
mod read;
pub mod reread;
mod schema;
mod settled;
mod stamp;
mod store;
pub mod testing;
pub mod tick;
pub mod time;
pub mod tool_ids;
mod tx;
mod value;
pub mod words;

pub use changes::{Changes, MapWrites};
pub use error::{KdmError, Result};
pub use ids::{ActorId, DocId, NodeRef, ObjectId};
pub use kdm_state::{DraftMerge, InvalidValue, InvalidValues, KdmState, TreeEntry, UndoOutcome, UndoTouch, Version};
pub use marks::TextRun;
pub use merge::{MergeAt, MergeConflict};
pub use origin::{Origin, OriginKind, UndoScope};
pub use schema::{
    AgentName, AgentNamesBy, Expand, FieldDef, FieldKind, KDM_VERSION, MarkDef, NumberLimits, OWN_ID, Precision, PrefixBy, ProjectedCommand,
    ReadOnlyWhen, SHARED_TYPES, Schema, StructuralConsequence, ToolIdDef, TypeDef, UNITS, UnitDef, ValueFormat, ValueKind, is_shared_type_name,
};
pub use tx::Tx;
