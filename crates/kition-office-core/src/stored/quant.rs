// Copied from kition-sdk crates/kition-office-core/src/stored/quant.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The grid a stored value lies on (rule N3): what an Office file can hold of it.
//!
//! The rule: a value enters a kit's model as the file stores it. A command that computes a length,
//! an angle or a fraction (a box grown to fit its text, a size scaled, a shrink-to-fit scale) gives
//! the model the value these functions answer, so the document held in memory is the document the
//! saved file opens as. The stored JSON holds points, degrees and fractions; these functions put
//! them on the grid of whole EMU (1/12,700 point), 1/60,000 degree and 1/100,000. The `*_units`
//! functions answer the whole number an Office file writes.

use crate::geom::{emu_to_pt, pt_to_emu};

/// The largest coordinate a file holds, in EMU (`ST_Coordinate`).
pub const MAX_EMU: i64 = 27_273_042_316_900;

/// A length (points) in EMU, as a file stores it: rounded, clamped to `ST_Coordinate`.
pub fn length_units(pt: f64) -> i64 {
    pt_to_emu(pt).clamp(-MAX_EMU, MAX_EMU)
}

/// A length (points) as a file stores it: a whole number of EMU.
pub fn length(pt: f64) -> f64 {
    emu_to_pt(length_units(pt))
}

/// A length that is never negative (`ST_PositiveCoordinate`: a size, a line width).
pub fn extent(pt: f64) -> f64 {
    emu_to_pt(length_units(pt).max(0))
}

/// Whether `pt` already is a length a file holds.
pub fn is_length(pt: f64) -> bool {
    length(pt) == pt
}

/// A direction (degrees) in 1/60,000 degree, as a file stores a rotation: within 0..360.
pub fn angle_units(deg: f64) -> i64 {
    if !deg.is_finite() {
        return 0;
    }
    ((deg.rem_euclid(360.0) * 60_000.0).round() as i64).clamp(0, 21_599_999)
}

/// A direction (degrees) as a file stores it: a whole number of 1/60,000 degree in 0..360.
pub fn angle(deg: f64) -> f64 {
    angle_units(deg) as f64 / 60_000.0
}

/// A signed angle (degrees: a hue offset, a skew) in 1/60,000 degree, not wrapped.
pub fn angle_offset_units(deg: f64) -> i64 {
    if deg.is_finite() { (deg * 60_000.0).round().clamp(-2.0e9, 2.0e9) as i64 } else { 0 }
}

/// A signed angle (degrees) as a file stores it: a whole number of 1/60,000 degree.
pub fn angle_offset(deg: f64) -> f64 {
    angle_offset_units(deg) as f64 / 60_000.0
}

/// A fraction in 1/100,000 (a percentage in thousandths), as a file stores a scale.
pub fn fraction_units(v: f64) -> i64 {
    if v.is_finite() { (v * 100_000.0).round().clamp(-2.0e9, 2.0e9) as i64 } else { 0 }
}

/// A fraction as a file stores it: a whole number of 1/100,000.
pub fn fraction(v: f64) -> f64 {
    fraction_units(v) as f64 / 100_000.0
}

/// A text size, character spacing or kerning threshold (points) in 1/100 point, as DrawingML
/// stores a run's `sz`, `spc` and `kern`.
pub fn text_points_units(pt: f64) -> i64 {
    if pt.is_finite() { (pt * 100.0).round().clamp(-2.0e9, 2.0e9) as i64 } else { 0 }
}

/// A text size, character spacing or kerning threshold (points) as a file stores it: a whole
/// number of 1/100 point.
pub fn text_points(pt: f64) -> f64 {
    text_points_units(pt) as f64 / 100.0
}
