// Copied from kition-sdk crates/kition-office-core/src/stored/geom.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! T7: a shape's geometry, in the form `KitDrawing` (DR6) describes it, with path shading and the
//! kept `a:custGeom` added.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A preset outline with its adjust values, or custom paths. Written as `KitDrawing` writes
/// geometry: `{"preset":"roundRect","adjust":{"adj":16667.0}}` or `{"paths":[…]}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Geom {
    /// A DrawingML preset (`ST_ShapeType`) and the adjust values given, by guide name, in the
    /// guide values' own units (the `val` of DrawingML's `a:gd`). A guide not given takes the
    /// preset's default. `adjust` is always written, `{}` when empty.
    Preset {
        preset: String,
        #[serde(default)]
        adjust: BTreeMap<String, f64>,
    },
    /// Sub-paths, each in its own coordinate space stretched over the shape. `source` is the
    /// file's `a:custGeom` element (guides, handles, connection sites, text box), written back as
    /// it was while `paths` are still what it evaluates to.
    Custom {
        paths: Vec<CustomPath>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
    },
}

impl Default for Geom {
    fn default() -> Self {
        Geom::preset("rect")
    }
}

impl Geom {
    pub fn preset(name: &str) -> Geom {
        Geom::Preset { preset: name.into(), adjust: BTreeMap::new() }
    }
    pub fn preset_name(&self) -> Option<&str> {
        match self {
            Geom::Preset { preset, .. } => Some(preset),
            Geom::Custom { .. } => None,
        }
    }
    /// The preset's adjust values in guide order (`adj` or `adj1`, `adj2`…), as
    /// [`crate::preset::build`] takes them; positions not given take the preset's default.
    pub fn adjust_values(&self) -> Vec<f64> {
        let Geom::Preset { preset, adjust } = self else { return Vec::new() };
        let mut out: Vec<f64> = Vec::new();
        for (guide, value) in adjust {
            let Some(index) = crate::model::guide_index(guide) else { continue };
            if index >= 16 || !value.is_finite() {
                continue;
            }
            if out.len() <= index {
                out.resize(index + 1, f64::NAN);
            }
            if let Some(slot) = out.get_mut(index) {
                *slot = *value;
            }
        }
        let defaults = crate::preset::info(preset).map(|i| i.defaults).unwrap_or(&[]);
        for (i, v) in out.iter_mut().enumerate() {
            if v.is_nan() {
                *v = defaults.get(i).copied().unwrap_or(0.0);
            }
        }
        out
    }
}

/// One custom sub-path in its own coordinate space `width` × `height`: SVG path data `d` (`M`, `L`, `C`,
/// `Q`, `Z`, absolute), whether it is filled and stroked, and how a filled path is shaded
/// (`shade`, left out for the shape's fill as it is).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CustomPath {
    pub width: f64,
    pub height: f64,
    pub d: String,
    pub filled: bool,
    pub stroked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shade: Option<PathShade>,
}

/// How a filled custom path shades the shape's fill (DrawingML `ST_PathFillMode`), for 3-D
/// looking faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PathShade {
    Lighten,
    LightenLess,
    Darken,
    DarkenLess,
}

impl CustomPath {
    /// How the path is filled, as [`crate::preset`] draws it.
    pub fn fill_mode(&self) -> crate::preset::FillMode {
        use crate::preset::FillMode;
        match (self.filled, self.shade) {
            (false, _) => FillMode::None,
            (true, None) => FillMode::Norm,
            (true, Some(PathShade::Lighten)) => FillMode::Lighten,
            (true, Some(PathShade::LightenLess)) => FillMode::LightenLess,
            (true, Some(PathShade::Darken)) => FillMode::Darken,
            (true, Some(PathShade::DarkenLess)) => FillMode::DarkenLess,
        }
    }
    /// A path of `w` × `h` with data `d`, filled as `mode` says, stroked or not.
    pub fn with_fill_mode(w: f64, h: f64, d: &str, mode: crate::preset::FillMode, stroked: bool) -> CustomPath {
        use crate::preset::FillMode;
        let (filled, shade) = match mode {
            FillMode::None => (false, None),
            FillMode::Norm => (true, None),
            FillMode::Lighten => (true, Some(PathShade::Lighten)),
            FillMode::LightenLess => (true, Some(PathShade::LightenLess)),
            FillMode::Darken => (true, Some(PathShade::Darken)),
            FillMode::DarkenLess => (true, Some(PathShade::DarkenLess)),
        };
        CustomPath { width: w, height: h, d: d.into(), filled, stroked, shade }
    }
}
