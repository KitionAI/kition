// Copied from kition-sdk crates/kition-office-core/src/stored/effects.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! T4: effects, in the form `KitDrawing` (DR24) describes them (`shadow`, `glow`), with the
//! inner shadow, soft edges, reflection and 3-D members added.

use serde::{Deserialize, Serialize};

use super::{is_false, is_one, is_true, is_zero, one, yes};
use kition_kdm::color::Color;

/// A shape's effects. Every member is optional; a translucent effect has its opacity in its
/// colour's `alpha`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Effects {
    /// The outer shadow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inner_shadow: Option<Shadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glow: Option<Glow>,
    /// Soft edges: the shape fades out over this many points inside its outline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soft_edge: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reflection: Option<Reflection>,
    /// The bevel preset of a 3-D format (`ST_BevelPresetType`: `circle`, `relaxedInset`…).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bevel: Option<String>,
    /// 3-D settings kept as read (`a:scene3d`, `a:sp3d`), written back unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw3d: Option<String>,
}

impl Effects {
    /// No effect to draw (kept 3-D XML aside).
    pub fn is_empty(&self) -> bool {
        self.shadow.is_none()
            && self.inner_shadow.is_none()
            && self.glow.is_none()
            && self.soft_edge.is_none()
            && self.reflection.is_none()
            && self.bevel.is_none()
    }
}

/// A shadow (`KitDrawing` DR24): the shape's silhouette in `color` (its `alpha` the shadow's
/// opacity), blurred by `blur` points, cast `distance` points in direction `angle` (degrees
/// clockwise from right: 90 is down). An outer shadow may be scaled (`sx`, `sy`) and skewed
/// (`kx`, `ky`, degrees) from `align`, for perspective shadows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shadow {
    pub color: Color,
    pub blur: f64,
    pub distance: f64,
    pub angle: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    #[serde(rename = "scaleX")]
    pub sx: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    #[serde(rename = "scaleY")]
    pub sy: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[serde(rename = "skewX")]
    pub kx: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[serde(rename = "skewY")]
    pub ky: f64,
    /// The point the shadow is scaled and skewed from; left out, the format's default (bottom).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<RectAlign>,
    /// Whether the shadow turns with the shape (default true).
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub rotate_with_shape: bool,
}

impl Shadow {
    /// A shadow in `color` with nothing else set.
    pub fn new(color: Color) -> Shadow {
        Shadow { color, blur: 0.0, distance: 0.0, angle: 0.0, sx: 1.0, sy: 1.0, kx: 0.0, ky: 0.0, align: None, rotate_with_shape: true }
    }
}

/// A glow (`KitDrawing` DR24): a soft band of `color` `size` points wide around the outline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Glow {
    pub color: Color,
    pub size: f64,
}

/// A reflection: the shape mirrored below itself, fading from `startOpacity` at `startPosition`
/// to `endOpacity` at `endPosition` (fractions of its height), blurred by `blur` and moved `distance`
/// points in direction `angle`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Reflection {
    #[serde(skip_serializing_if = "is_zero")]
    pub blur: f64,
    #[serde(skip_serializing_if = "is_one")]
    #[serde(rename = "startOpacity")]
    pub start_alpha: f64,
    #[serde(skip_serializing_if = "is_zero")]
    #[serde(rename = "startPosition")]
    pub start_pos: f64,
    #[serde(skip_serializing_if = "is_zero")]
    #[serde(rename = "endOpacity")]
    pub end_alpha: f64,
    #[serde(skip_serializing_if = "is_one")]
    #[serde(rename = "endPosition")]
    pub end_pos: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub distance: f64,
    /// Horizontal scale of the mirror image (1 is its own width).
    #[serde(skip_serializing_if = "is_one")]
    #[serde(rename = "scaleX")]
    pub sx: f64,
    /// Vertical scale of the mirror image (-1, the default, is a full-height mirror image).
    #[serde(skip_serializing_if = "is_minus_one")]
    #[serde(rename = "scaleY")]
    pub sy: f64,
    /// Offset direction, degrees (default 90, down).
    #[serde(skip_serializing_if = "is_ninety")]
    pub angle: f64,
    /// Direction the fade runs in, degrees (default 90).
    #[serde(skip_serializing_if = "is_ninety")]
    pub fade_angle: f64,
    /// Skew angles, degrees.
    #[serde(skip_serializing_if = "is_zero")]
    #[serde(rename = "skewX")]
    pub kx: f64,
    #[serde(skip_serializing_if = "is_zero")]
    #[serde(rename = "skewY")]
    pub ky: f64,
    /// The point the reflection is scaled from (default `bottomLeft`).
    #[serde(skip_serializing_if = "RectAlign::is_bottom_left")]
    pub align: RectAlign,
    /// Whether the reflection turns with the shape (default false).
    #[serde(skip_serializing_if = "is_false")]
    pub rotate_with_shape: bool,
}

impl Default for Reflection {
    fn default() -> Self {
        Reflection {
            blur: 0.0,
            start_alpha: 1.0,
            start_pos: 0.0,
            end_alpha: 0.0,
            end_pos: 1.0,
            distance: 0.0,
            sx: 1.0,
            sy: -1.0,
            angle: 90.0,
            fade_angle: 90.0,
            kx: 0.0,
            ky: 0.0,
            align: RectAlign::BottomLeft,
            rotate_with_shape: false,
        }
    }
}

fn is_minus_one(v: &f64) -> bool {
    *v == -1.0
}

fn is_ninety(v: &f64) -> bool {
    *v == 90.0
}

/// A point of a rectangle: its corners, the middles of its edges, and its centre (the nine-grid
/// words).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RectAlign {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl RectAlign {
    pub const ALL: [RectAlign; 9] = [
        RectAlign::TopLeft,
        RectAlign::Top,
        RectAlign::TopRight,
        RectAlign::Left,
        RectAlign::Center,
        RectAlign::Right,
        RectAlign::BottomLeft,
        RectAlign::Bottom,
        RectAlign::BottomRight,
    ];

    pub(crate) fn is_bottom_left(&self) -> bool {
        *self == RectAlign::BottomLeft
    }

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            RectAlign::TopLeft => "topLeft",
            RectAlign::Top => "top",
            RectAlign::TopRight => "topRight",
            RectAlign::Left => "left",
            RectAlign::Center => "center",
            RectAlign::Right => "right",
            RectAlign::BottomLeft => "bottomLeft",
            RectAlign::Bottom => "bottom",
            RectAlign::BottomRight => "bottomRight",
        }
    }

    /// Its DrawingML name (`ST_RectAlignment`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            RectAlign::TopLeft => "tl",
            RectAlign::Top => "t",
            RectAlign::TopRight => "tr",
            RectAlign::Left => "l",
            RectAlign::Center => "ctr",
            RectAlign::Right => "r",
            RectAlign::BottomLeft => "bl",
            RectAlign::Bottom => "b",
            RectAlign::BottomRight => "br",
        }
    }

    /// The point a DrawingML `algn` names.
    pub fn from_ooxml(name: &str) -> Option<RectAlign> {
        RectAlign::ALL.into_iter().find(|a| a.ooxml() == name)
    }
}
