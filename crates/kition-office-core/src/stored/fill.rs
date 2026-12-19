// Copied from kition-sdk crates/kition-office-core/src/stored/fill.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! T2: a fill, in the form `KitDrawing` (DR7, DR23) describes one, with picture, pattern, group
//! and background fills added.

use serde::{Deserialize, Serialize};

use super::picture::PictureFill;
use super::{is_false, is_true, yes};
use kition_kdm::color::Color;

/// How an area is filled. Written as an object with one member, the fill's kind:
/// `{"none":true}`, `{"color":{…}}`, `{"gradient":{…}}`, `{"picture":{…}}`, `{"pattern":{…}}`,
/// `{"group":true}`, `{"background":true}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "FillRepr", into = "FillRepr")]
pub enum Fill {
    /// Not filled.
    None,
    /// One colour.
    Solid(Color),
    Gradient(Gradient),
    Picture(Box<PictureFill>),
    Pattern(PatternFill),
    /// The containing group's fill.
    Group,
    /// The slide's or page's background behind the shape.
    Background,
}

impl Fill {
    pub fn solid(color: Color) -> Fill {
        Fill::Solid(color)
    }
    pub fn is_none(&self) -> bool {
        matches!(self, Fill::None)
    }
}

/// [`Fill`] as written.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FillRepr {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    none: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gradient: Option<Gradient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    picture: Option<Box<PictureFill>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pattern: Option<PatternFill>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    background: Option<bool>,
}

impl From<Fill> for FillRepr {
    fn from(f: Fill) -> FillRepr {
        match f {
            Fill::None => FillRepr { none: Some(true), ..Default::default() },
            Fill::Solid(c) => FillRepr { color: Some(c), ..Default::default() },
            Fill::Gradient(g) => FillRepr { gradient: Some(g), ..Default::default() },
            Fill::Picture(p) => FillRepr { picture: Some(p), ..Default::default() },
            Fill::Pattern(p) => FillRepr { pattern: Some(p), ..Default::default() },
            Fill::Group => FillRepr { group: Some(true), ..Default::default() },
            Fill::Background => FillRepr { background: Some(true), ..Default::default() },
        }
    }
}

impl TryFrom<FillRepr> for Fill {
    type Error = String;
    fn try_from(r: FillRepr) -> Result<Fill, String> {
        let mut found = Vec::new();
        if let Some(flag) = r.none {
            found.push(flag.then_some(Fill::None));
        }
        if let Some(c) = r.color {
            found.push(Some(Fill::Solid(c)));
        }
        if let Some(g) = r.gradient {
            found.push(Some(Fill::Gradient(g)));
        }
        if let Some(p) = r.picture {
            found.push(Some(Fill::Picture(p)));
        }
        if let Some(p) = r.pattern {
            found.push(Some(Fill::Pattern(p)));
        }
        if let Some(flag) = r.group {
            found.push(flag.then_some(Fill::Group));
        }
        if let Some(flag) = r.background {
            found.push(flag.then_some(Fill::Background));
        }
        match found.pop() {
            Some(Some(fill)) if found.is_empty() => Ok(fill),
            Some(None) if found.is_empty() => Err("`none`, `group` and `background` are written `true`".into()),
            _ => Err("a fill has exactly one of `none`, `color`, `gradient`, `picture`, `pattern`, `group` or `background`".into()),
        }
    }
}

/// One colour of a gradient at `pos` (0 to 1 along it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradientStop {
    #[serde(rename = "position")]
    pub pos: f64,
    pub color: Color,
}

/// A gradient (`KitDrawing` DR23): its stops in order, and a linear direction (`angle`, degrees
/// clockwise from left to right) or a `path` out from a focus rectangle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gradient {
    pub stops: Vec<GradientStop>,
    /// The direction of a linear gradient, degrees (written for a path gradient too, as 0).
    #[serde(default)]
    pub angle: f64,
    /// A path gradient's outline; `None` for a linear gradient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<GradientPath>,
    /// A path gradient's focus rectangle: its insets left, top, right, bottom as fractions of the
    /// box. Left out: the centre, `[0.5, 0.5, 0.5, 0.5]`.
    #[serde(default = "centre", skip_serializing_if = "is_centre", with = "super::ratio_sides")]
    pub focus: [f64; 4],
    /// A linear gradient's angle is scaled with the shape's aspect ratio.
    #[serde(default, skip_serializing_if = "is_false")]
    pub scaled: bool,
    /// The tile rectangle's insets (left, top, right, bottom) as fractions of the shape's box;
    /// negative values grow it past that edge. Left out: the box itself.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "super::ratio_sides::option")]
    pub tile_rect: Option<[f64; 4]>,
    /// Whether the gradient turns with the shape (default true).
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub rotate_with_shape: bool,
}

/// A path gradient's focus at the centre of the box.
pub const CENTRE: [f64; 4] = [0.5; 4];

fn centre() -> [f64; 4] {
    CENTRE
}

fn is_centre(f: &[f64; 4]) -> bool {
    *f == CENTRE
}

impl Gradient {
    /// A linear gradient through `stops` at `angle` degrees.
    pub fn linear(stops: Vec<GradientStop>, angle: f64) -> Gradient {
        Gradient { stops, angle, path: None, focus: CENTRE, scaled: false, tile_rect: None, rotate_with_shape: true }
    }
    /// A path gradient through `stops` out from the centre along `path`.
    pub fn along(stops: Vec<GradientStop>, path: GradientPath) -> Gradient {
        Gradient { path: Some(path), ..Gradient::linear(stops, 0.0) }
    }
}

/// The outline a path gradient follows: a circle, a rectangle or the shape's own outline. In
/// DrawingML (`ST_PathShadeType`) the rectangle is `rect`; [`GradientPath::ooxml`] and
/// [`GradientPath::from_ooxml`] convert at that boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "String")]
pub enum GradientPath {
    Circle,
    Rectangle,
    Shape,
}

/// The words a gradient path is written in, for error messages.
pub const GRADIENT_PATH_WORDS: &str = "a gradient's `path` is one of circle, rectangle, shape";

impl GradientPath {
    pub const ALL: [GradientPath; 3] = [GradientPath::Circle, GradientPath::Rectangle, GradientPath::Shape];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            GradientPath::Circle => "circle",
            GradientPath::Rectangle => "rectangle",
            GradientPath::Shape => "shape",
        }
    }

    /// The path `name` names, as stored.
    pub fn parse(name: &str) -> Option<GradientPath> {
        GradientPath::ALL.into_iter().find(|p| p.name() == name)
    }

    /// Its DrawingML name (`ST_PathShadeType`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            GradientPath::Circle => "circle",
            GradientPath::Rectangle => "rect",
            GradientPath::Shape => "shape",
        }
    }

    /// The path a DrawingML `a:path`'s `path` names.
    pub fn from_ooxml(name: &str) -> Option<GradientPath> {
        GradientPath::ALL.into_iter().find(|p| p.ooxml() == name)
    }
}

impl TryFrom<String> for GradientPath {
    type Error = String;
    fn try_from(name: String) -> Result<GradientPath, String> {
        GradientPath::parse(&name).ok_or_else(|| format!("{GRADIENT_PATH_WORDS}, not `{name}`"))
    }
}

/// A two-colour pattern: its preset in plain words (`percent5`, `darkDownwardDiagonal`,
/// `smallCheck`…, [`crate::drawingml::PATTERN_PRESETS`]), the foreground and the background
/// colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatternFill {
    #[serde(deserialize_with = "crate::drawingml::pattern_preset")]
    pub preset: String,
    pub fg: Color,
    pub bg: Color,
}
