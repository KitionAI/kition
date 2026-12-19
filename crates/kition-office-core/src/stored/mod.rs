// Copied from kition-sdk crates/kition-office-core/src/stored/mod.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The values doc, sheet and slide store in their files (`content.json`): colours, fills, lines,
//! effects, themes, frames, geometry, pictures, the text of shapes ([`TextBody`]), charts
//! ([`Chart`]) and document properties. Each type here is the one stored form of its value in all
//! three kits; the kits keep their own placement, body text and table types and use these for the
//! rest. The colour is `kition_kdm::color::Color` (`kdm.Color`), the one every kit stores.
//!
//! The JSON follows the drawing description of the `KitDrawing` set wherever that set names a
//! member (`docs/platform/sets/drawing.md`): a colour, a fill, a stroke, effects, geometry and a
//! frame are written as `drawing.describe` gives them, so a described value reads as the stored
//! type and is written back unchanged. What the set does not name follows three rules
//! (`docs/platform/office-types.md`):
//!
//! - **N1** Keys are lower camel case; a unit enum is a lower camel case string; an enum that
//!   carries data is tagged by `kind` (`{"kind":"tile",…}`).
//! - **N2** A member that is not set is left out, never `null`; a member equal to its default is
//!   left out where its type says so. Reading, a member left out takes its default.
//! - **N3** Lengths are points, angles degrees clockwise, ratios fractions (0 to 1). A value is
//!   stored on the grid [`quant`] gives (whole EMU, 1/60,000 degree, 1/100,000), so a value read
//!   from an Office file and the same value written back are equal.
//!
//! [`model`](crate::model) is the description commands take; the conversions between the two are
//! in this module ([`ConvertError`]).

mod chart;
mod convert;
mod definitions;
mod effects;
mod fill;
mod geom;
mod line;
mod picture;
mod props;
pub mod quant;
mod text;
mod theme;

#[cfg(test)]
mod chart_tests;
#[cfg(test)]
mod definition_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod text_tests;

pub use chart::{
    Area, Axis, AxisKind, AxisPos, BLANKS_AS, BarType, CellRef, Cells, Chart, ChartKept, ChartText, CrossBetween, Crosses, DataLabels, DataPoint,
    DataTable, ElementFormat, ErrorBars, LabelFormat, LabelPos, ManualLayout, NumberData, OF_PIE, PointLabels, RADAR_STYLES, SCATTER_STYLES,
    SPLIT_TYPES, Series, SeriesName, TickLabelPos, TickMark, Trendline, UpDownBars, View3d, split_type_from_ooxml, split_type_ooxml,
};
pub use convert::{ConvertError, described_colour, stored_colour};
pub use definitions::shared_type_definitions;
pub use effects::{Effects, Glow, RectAlign, Reflection, Shadow};
pub use fill::{CENTRE, Fill, GRADIENT_PATH_WORDS, Gradient, GradientPath, GradientStop, PatternFill};
pub use geom::{CustomPath, Geom, PathShade};
pub use line::{Compound, Dash, DashPreset, Line, LineCap, LineEnd, LineEndKind, LineEndSize, LineJoin, PenAlign};
pub use picture::{Crop, KeptRel, NO_CROP, PictureAdjust, PictureFill, PictureMode, TileFlip};
pub use props::{DocProps, PropValue};
pub use text::{
    ALIGN_LAST_WORDS, ALIGN_WORDS, Action, Align, AlignLast, Autofit, Bullet, Caps, Expand, FontAlign, GAP_FORMS, Hyperlink, JUSTIFY_BY_WORDS,
    JustifyBy, LevelStyle, ListStyle, MarkValue, ParaProps, Paragraph, RUN_MARKS, Run, RunKind, RunMark, RunProps, SPACING_FORMS, Spacing,
    Strikethrough, THEME_FONT_COMPLEX_SCRIPT_WORDS, THEME_FONT_EAST_ASIAN_WORDS, THEME_FONT_WORDS, TabAlign, TabStop, TextBody, TextDirection,
    ThemeFontWord, Underline, VerticalAlign, Warp, join_theme_font, read_gap, read_line_spacing, run_mark, split_theme_font,
};
pub use theme::{ColorMap, ColorScheme, FontCollection, FontRef, FontScheme, FontSet, FormatScheme, ScriptFont, ShapeStyle, StyleRef, Theme};

/// A shape's frame (offset, size, rotation, flips): the same type the drawing description uses.
pub use crate::geom::Xfrm;

// serde helpers shared by the files of this module.

use kition_kdm::color::Color;

/// A paint as written where `KitDrawing` names a `color`: one colour is `color`, any other paint
/// (a gradient, a picture, a pattern, none) is `fill`.
fn split_paint(fill: Option<Fill>) -> (Option<Color>, Option<Fill>) {
    match fill {
        Some(Fill::Solid(c)) => (Some(c), None),
        other => (None, other),
    }
}

/// [`split_paint`] read back: at most one of the two, and `fill` never one colour.
fn join_paint(color: Option<Color>, fill: Option<Fill>) -> Result<Option<Fill>, String> {
    match (color, fill) {
        (Some(_), Some(_)) => Err("give `color` for one colour or `fill` for another paint, not both".into()),
        (None, Some(Fill::Solid(_))) => Err("one colour is `color`, not `fill`".into()),
        (Some(c), None) => Ok(Some(Fill::Solid(c))),
        (None, fill) => Ok(fill),
    }
}

/// [`split_paint`] for a flattened member: `#[serde(flatten, with = "paint")]`.
mod paint {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::Fill;
    use kition_kdm::color::Color;

    #[derive(Default, Serialize, Deserialize)]
    #[serde(default)]
    struct Paint {
        #[serde(skip_serializing_if = "Option::is_none")]
        color: Option<Color>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fill: Option<Fill>,
    }

    pub fn serialize<S: Serializer>(fill: &Option<Fill>, s: S) -> Result<S::Ok, S::Error> {
        let (color, fill) = super::split_paint(fill.clone());
        Paint { color, fill }.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Fill>, D::Error> {
        let paint = Paint::deserialize(d)?;
        super::join_paint(paint.color, paint.fill).map_err(D::Error::custom)
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

fn is_true(v: &bool) -> bool {
    *v
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn yes() -> bool {
    true
}

fn one() -> f64 {
    1.0
}

/// Four sides as fractions of a box, written by name, `{left, top, right, bottom}`, a side at 0
/// left out (`{}` is none cut off): a crop, a gradient's focus and tile rectangle, a stretched
/// picture's fill rectangle. `[left, top, right, bottom]` in memory; read from an object by name
/// only, never from an array. A kit that stores such a value of its own (a picture's crop) writes it
/// with `#[serde(with = "kition_office_core::stored::ratio_sides")]`.
pub mod ratio_sides {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::{Map, Value};

    #[derive(Default, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct Named {
        #[serde(skip_serializing_if = "super::is_zero")]
        left: f64,
        #[serde(skip_serializing_if = "super::is_zero")]
        top: f64,
        #[serde(skip_serializing_if = "super::is_zero")]
        right: f64,
        #[serde(skip_serializing_if = "super::is_zero")]
        bottom: f64,
    }

    pub fn serialize<S: Serializer>(sides: &[f64; 4], s: S) -> Result<S::Ok, S::Error> {
        let [left, top, right, bottom] = *sides;
        Named { left, top, right, bottom }.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[f64; 4], D::Error> {
        let Ok(map) = Map::<String, Value>::deserialize(d) else {
            return Err(D::Error::custom("four sides are {left, top, right, bottom} by name (fractions, each 0 when left out), not an array"));
        };
        let named: Named = serde_json::from_value(Value::Object(map)).map_err(|e| D::Error::custom(format!("four sides: {e}")))?;
        Ok([named.left, named.top, named.right, named.bottom])
    }

    /// The same, for an optional member.
    pub mod option {
        use serde::{Deserializer, Serializer};

        pub fn serialize<S: Serializer>(sides: &Option<[f64; 4]>, s: S) -> Result<S::Ok, S::Error> {
            match sides {
                Some(sides) => super::serialize(sides, s),
                None => s.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[f64; 4]>, D::Error> {
            super::deserialize(d).map(Some)
        }
    }
}
