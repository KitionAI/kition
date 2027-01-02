// Copied from kition-sdk crates/kition-office-core/src/lib.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! What Kition's Office kits (doc, sheet, slide) share: one implementation of the objects all
//! three hold, so each is drawn, edited, read and written the same way in every kit. Today the
//! drawing objects (Kit Harness Protocol set `KitDrawing 1.0`), charts, ink, text warps, and
//! equations ([`math`]: the model, its text forms, its OMML codec and its layout, set in the
//! kit's fonts), and smart graphics ([`smartart`], OOXML diagrams) with the DrawingML colours
//! they use ([`drawingml`]). Shared readers take the kit's own XML tree through [`xml::Xml`].
//!
//! The dependency direction is kit adapter → this crate: nothing here knows a kit, its document
//! model, its renderer, or Kition. A kit keeps its own placement (Word's floats, Sheet's cell
//! anchors, Slide's placeholders), object identity, transactions, and file packaging, and uses:
//!
//! - [`geom`] and [`preset`]: points and EMU, frames ([`Xfrm`]), and the preset shape outlines
//!   (written from ECMA-376's preset names and adjust semantics);
//! - [`model`]: the `DrawingObject` description agents read and commands take;
//! - [`ops`]: typed, validated operations ([`ops::DrawingOp`]) parsed from `drawing.*` command
//!   parameters, applied to a [`model::DrawingObject`];
//! - [`edit`]: handles, hit testing and the gesture state machine (preview while dragging, one
//!   operation on release, nothing on cancel);
//! - [`display`]: what to paint for an object, as paths and paints for the kit's renderer;
//! - [`chart`] and [`ink`]: charts (`KitDrawing` 1.1) and ink strokes (1.2);
//! - [`camera`]: where a 3-D rotation (`a:scene3d`) shows the points of a drawing;
//! - [`custgeom`]: DrawingML custom geometry (`a:custGeom`) read from a kit's XML tree into
//!   stored paths, and written back;
//! - [`encryption`]: Office files that open only with a password, decrypted and encrypted;
//! - [`original`]: a saved file whose unchanged parts are as the opened file had them;
//! - [`stored`]: the values the kits store in their files (colours, fills, lines, effects,
//!   themes, geometry, pictures, document properties), one JSON form for all three.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod arrange;
pub mod camera;
pub mod chart;
pub mod connect;
pub mod custgeom;
pub mod display;
pub mod drawingml;
pub mod edit;
pub mod encryption;
pub mod geom;
pub mod ink;
pub mod math;
pub mod merge;
pub mod model;
pub mod ops;
pub mod original;
pub mod preset;
pub mod sides;
pub mod smartart;
pub mod stored;
pub mod stroke;
pub mod table;
pub mod warp;
pub mod xml;

pub use geom::*;
/// The kurbo this crate's paths and points are, for kits that draw them.
pub use kurbo;
