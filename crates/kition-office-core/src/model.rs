// Copied from kition-sdk crates/kition-office-core/src/model.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The `DrawingObject` description (`KitDrawing 1.0` DR1 to DR8): what `drawing.describe`
//! returns and what `drawing.insert` and `drawing.format` take. It is an exchange form: a kit
//! converts its own object to it and writes changed members back, keeping what it does not cover.

use std::collections::BTreeMap;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(test)]
use kition_kdm::color::ColorMod;
use kition_kdm::color::{RawMod, Rgb, fold_alpha};

use crate::geom::Xfrm;

/// Longest text a description or a command carries in one object (characters).
pub const MAX_TEXT: usize = 1_000_000;
/// Most paragraphs or runs in one text body.
pub const MAX_ITEMS: usize = 100_000;

/// One drawing object, described.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DrawingObject {
    /// The kit's object id (DR2); empty in an object being inserted.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub kind: ObjectKind,
    pub frame: Xfrm,
    pub placement: Placement,
    pub geometry: Geometry,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Fill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Stroke>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<TextBody>,
    /// A chart's description (`KitDrawing` 1.1, DR15); only on objects of kind `chart`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart: Option<crate::chart::ChartSpec>,
    /// A picture's description ([`PictureSpec`]); only on objects of kind `picture`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<PictureSpec>,
    /// A table's description ([`crate::table::TableSpec`]); only on objects of kind `table`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<crate::table::TableSpec>,
    /// An ink object's strokes (`KitDrawing` 1.2); only on objects of kind `ink`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<Vec<crate::ink::InkStroke>>,
    /// A group's members, bottom to top, by id (`KitDrawing` 1.4, DR22); only on objects of
    /// kind `group`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<String>>,
    /// Shadow and glow (`KitDrawing` 1.4, DR24); absent when the object has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effects: Option<Effects>,
    /// A connector's glued ends (`KitDrawing` 1.4, DR25); only on connectors.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<crate::connect::Connection>,
}

/// An object's effects (DR24).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Effects {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glow: Option<Glow>,
    /// Soft edges: the shape fades out over this many points inside its outline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soft_edge: Option<f64>,
    /// A reflection below the shape, in the stored members (`office.Reflection`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reflection: Option<crate::stored::Reflection>,
}

impl Effects {
    pub fn is_empty(&self) -> bool {
        self.shadow.is_none() && self.glow.is_none() && self.soft_edge.is_none() && self.reflection.is_none()
    }
}

/// An outer shadow: the silhouette in `color` (its `alpha` the shadow's opacity), blurred by
/// `blur` points, cast `distance` points in direction `angle` (degrees clockwise from right).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shadow {
    #[serde(deserialize_with = "lenient::colour")]
    pub color: Color,
    pub blur: f64,
    pub distance: f64,
    pub angle: f64,
}

/// A glow `size` points wide around the outline, in `color` (its `alpha` the opacity).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Glow {
    #[serde(deserialize_with = "lenient::colour")]
    pub color: Color,
    pub size: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ObjectKind {
    #[default]
    Shape,
    TextBox,
    /// `KitDrawing` 1.1.
    Chart,
    /// `KitDrawing` 1.2: one or more ink strokes.
    Ink,
    /// `KitDrawing` 1.4 (DR22): objects grouped; `members` lists them.
    Group,
    /// A table (`table` holds its cells, sizes, style and options, [`crate::table::TableSpec`]).
    Table,
    /// A picture (`picture`, [`PictureSpec`]).
    Picture,
}

/// A picture object's picture. `drawing.insert {kind: "picture", frame, picture: {path}}` takes
/// the workspace path of the image file (the server checks it is inside the workspace, KHP A29);
/// `drawing.describe` answers the picture as the document holds it, by its `media` id (the stored
/// `office.Picture`'s), and its alternative text. A described picture names no path.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PictureSpec {
    /// The image file to insert, relative to the workspace (insert only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The picture in the document, by the kit's media id (described only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    /// The alternative text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// How the frame is kept (DR5): `kind` plus the kit's own members, passed through unchanged.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Placement {
    pub kind: PlacementKind,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlacementKind {
    #[default]
    Slide,
    Float,
    Inline,
    Cell,
}

/// Preset geometry with adjust values by guide name, or custom paths (DR6).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Geometry {
    Preset {
        preset: String,
        #[serde(default)]
        adjust: BTreeMap<String, f64>,
    },
    Custom {
        paths: Vec<CustomPath>,
    },
}

impl Default for Geometry {
    fn default() -> Self {
        Geometry::preset("rect")
    }
}

impl Geometry {
    pub fn preset(name: &str) -> Self {
        Geometry::Preset { preset: name.into(), adjust: BTreeMap::new() }
    }

    /// The preset's adjust values in guide order (`adj` or `adj1`, `adj2`…), as
    /// [`crate::preset::build`] takes them; positions not named take the preset's default.
    pub fn adjust_values(&self) -> Vec<f64> {
        let Geometry::Preset { preset, adjust } = self else { return Vec::new() };
        let mut out: Vec<f64> = Vec::new();
        for (name, value) in adjust {
            let Some(index) = guide_index(name) else { continue };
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

/// `adj` → 0, `adjN` → N − 1.
pub fn guide_index(name: &str) -> Option<usize> {
    match name.strip_prefix("adj")? {
        "" => Some(0),
        n => n.parse::<usize>().ok()?.checked_sub(1),
    }
}

/// One custom path in its own coordinate space `width` × `height`, stretched over the frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CustomPath {
    pub width: f64,
    pub height: f64,
    /// SVG path data in the path's space (`M`, `L`, `C`, `Q`, `Z`, absolute).
    pub d: String,
    /// Filled (false for an open line).
    pub filled: bool,
    pub stroked: bool,
}

/// The theme colour slots a description names (DR7).
pub const THEME_SLOTS: [&str; 16] = [
    "accent1",
    "accent2",
    "accent3",
    "accent4",
    "accent5",
    "accent6",
    "text1",
    "background1",
    "text2",
    "background2",
    "dark1",
    "light1",
    "dark2",
    "light2",
    "hyperlink",
    "followedHyperlink",
];

/// A colour of a drawing object (DR7): the shared colour every kit stores, `kdm.Color`, with
/// every base it has (`rgb`, `rgbFloat`, `theme`, `preset`, `system`, `cmyk`, `gray`, `lab`,
/// `spot`, `index`), its opacity and its transforms, written and read back as it is. A drawing
/// leaves a colour it inherits out, so `auto`, `byLayer` and `byBlock` are not a drawing's
/// colours ([`drawing_colour`]); nor is the theme's `placeholder` slot.
pub use kition_kdm::color::{Color, ColorBase, SchemeSlot};

/// Why `c` is not a colour a drawing object holds, if it is not: a base the drawing leaves out
/// (`auto`, `byLayer`, `byBlock`, the `placeholder` slot), an opacity outside 0 to 1, more than
/// 16 transforms.
pub fn drawing_colour(c: &Color) -> Result<(), String> {
    match &c.base {
        ColorBase::Auto | ColorBase::ByLayer | ColorBase::ByBlock => {
            return Err(
                "a drawing's colour is a colour of its own (`auto`, `byLayer` and `byBlock` are not): leave the member out to inherit it".into()
            );
        }
        ColorBase::Theme(SchemeSlot::Placeholder) => {
            return Err(format!("`placeholder` is not a theme slot a drawing names: one of {}", THEME_SLOTS.join(", ")));
        }
        _ => {}
    }
    if c.alpha.is_some_and(|a| !(0.0..=1.0).contains(&a)) {
        return Err("a colour's `alpha` is from 0 (clear) to 1 (opaque)".into());
    }
    if c.mods.len() > 16 {
        return Err("a colour has at most 16 transforms".into());
    }
    Ok(())
}

/// Whether `c` is a colour a drawing object holds ([`drawing_colour`]).
pub fn colour_is_valid(c: &Color) -> bool {
    drawing_colour(c).is_ok()
}

/// The colour object `v`, as a command gives it: one base (`{"rgb": "#RRGGBB"}`, `{"theme":
/// "accent1"}`, `{"cmyk": [c, m, y, k]}` …), `alpha` from 0 to 1, and `mods`, where an `alpha`
/// transform is read into the opacity (DR-S3). Refused, with the reason: a string, a member no
/// colour has, a base a drawing leaves out ([`drawing_colour`]).
pub fn colour_object(v: &serde_json::Value) -> Result<Color, String> {
    let serde_json::Value::Object(members) = v else {
        return Err(match v {
            serde_json::Value::String(s) => string_colour(s),
            _ => COLOUR_FORMS.into(),
        });
    };
    let mut members = members.clone();
    if let Some(mods) = members.remove("mods") {
        let mut alpha = match members.get("alpha") {
            None => None,
            Some(a) => Some(a.as_f64().ok_or("a colour's `alpha` is a number from 0 (clear) to 1 (opaque)")?),
        };
        let raw: Vec<RawMod> = serde_json::from_value(mods).map_err(|e| e.to_string())?;
        let mods = fold_alpha(raw, &mut alpha)?;
        if let Some(a) = alpha {
            members.insert("alpha".into(), serde_json::json!(a));
        }
        if !mods.is_empty() {
            members.insert("mods".into(), serde_json::to_value(&mods).map_err(|e| e.to_string())?);
        }
    }
    let color: Color = serde_json::from_value(serde_json::Value::Object(members)).map_err(|e| e.to_string())?;
    drawing_colour(&color)?;
    Ok(color)
}

/// A colour a command parameter gives (the shared drawing commands): the colour object only
/// ([`colour_object`]); a string (`"#FF0000"`, `"accent1"`) is refused with the object it stands
/// for.
pub fn color_param(v: &serde_json::Value) -> Result<Color, String> {
    colour_object(v)
}

/// A colour a kit passes in its own code: the colour object ([`colour_object`]), or, until the
/// kits have moved to the object, `"#RRGGBB"` or a theme slot's name alone. Commands take the
/// object only ([`color_param`]).
pub fn parse_color(v: &serde_json::Value) -> Result<Color, String> {
    match v {
        serde_json::Value::String(s) if THEME_SLOTS.contains(&s.as_str()) => Ok(Color::theme(SchemeSlot::parse(s).ok_or_else(|| string_colour(s))?)),
        serde_json::Value::String(s) => Rgb::parse(s).map(Color::rgb).ok_or_else(|| format!("`{s}` is not a #RRGGBB colour or a theme slot")),
        other => colour_object(other),
    }
}

/// [`parse_color`], `None` for a value that is no colour.
pub fn color_from_value(v: &serde_json::Value) -> Option<Color> {
    parse_color(v).ok()
}

/// Reads a drawing object's colour member as [`parse_color`] does: the colour object, or, until
/// the kits have moved to the object, its short string forms.
pub(crate) mod lenient {
    use super::{Color, parse_color};
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer};

    pub fn colour<'de, D: Deserializer<'de>>(d: D) -> Result<Color, D::Error> {
        parse_color(&serde_json::Value::deserialize(d)?).map_err(D::Error::custom)
    }

    pub fn option<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Color>, D::Error> {
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::Null => Ok(None),
            v => parse_color(&v).map(Some).map_err(D::Error::custom),
        }
    }
}

/// The colour objects a drawing takes, for an error.
pub const COLOUR_FORMS: &str = "a colour is one of {\"rgb\": \"#RRGGBB\"}, {\"theme\": \"accent1\"}, {\"rgbFloat\": [r, g, b]}, {\"gray\": 0.5}, \
     {\"cmyk\": [c, m, y, k]}, {\"lab\": [l, a, b]}, {\"preset\": \"lightGray\"}, {\"system\": \"windowText\", \"last\": \"#RRGGBB\"}, \
     {\"spot\": \"<ink>\", \"fallback\": {...}} or {\"index\": n}, with `alpha` (0 to 1) and `mods` when needed";

/// Why a command refuses the colour `s` given as a string: the colour object it stands for.
pub fn string_colour(s: &str) -> String {
    let object = if THEME_SLOTS.contains(&s) {
        format!("{{\"theme\": \"{s}\"}}")
    } else if let Some(rgb) = Rgb::parse(s) {
        format!("{{\"rgb\": \"{rgb}\"}}")
    } else {
        "{\"rgb\": \"#RRGGBB\"}".to_owned()
    };
    format!("a colour is an object, not the string `{s:?}`: write {object}; {COLOUR_FORMS}")
}

/// A fill: a color, or none (DR7). A kit describes fills `KitDrawing 1.0` cannot set (a
/// gradient, a picture, a pattern) as [`Fill::Other`] with their kind; commands never take one.
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    None,
    Solid(Color),
    /// `KitDrawing` 1.4 (DR23): a gradient.
    Gradient(Gradient),
    /// A two-colour pattern (`{pattern: {preset, fg, bg}}`, the stored `office.Fill.Pattern`).
    Pattern(PatternFill),
    /// The slide's or page's background shows through (`{background: true}`).
    Background,
    Other(String),
}

/// A pattern fill: a DrawingML preset pattern's word (`percent50`, `darkDownwardDiagonal`) in a
/// foreground and a background colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternFill {
    pub preset: String,
    #[serde(deserialize_with = "lenient::colour")]
    pub fg: Color,
    #[serde(deserialize_with = "lenient::colour")]
    pub bg: Color,
}

/// One colour of a gradient at `pos` (0 to 1 along it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    #[serde(rename = "position")]
    pub pos: f64,
    #[serde(deserialize_with = "lenient::colour")]
    pub color: Color,
}

/// A gradient fill (DrawingML `a:gradFill`): two to ten stops in order, and a linear direction
/// (`angle`, degrees clockwise from left to right) or a `path` from the centre (`circle`,
/// `rectangle`, `shape`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Gradient {
    pub stops: Vec<GradientStop>,
    pub angle: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Gradient paths, as stored ([`crate::stored::GradientPath`]).
pub const GRADIENT_PATHS: [&str; 3] = ["circle", "rectangle", "shape"];

impl Gradient {
    pub fn is_valid(&self) -> bool {
        (2..=10).contains(&self.stops.len())
            && self.stops.iter().all(|s| s.pos.is_finite() && (0.0..=1.0).contains(&s.pos) && colour_is_valid(&s.color))
            && self.stops.windows(2).all(|w| w[0].pos <= w[1].pos)
            && self.angle.is_finite()
            && self.path.as_deref().is_none_or(|p| GRADIENT_PATHS.contains(&p))
    }
}

impl Serialize for Fill {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Fill::None => serde_json::json!({ "none": true }).serialize(s),
            Fill::Solid(color) => serde_json::json!({ "color": color }).serialize(s),
            Fill::Gradient(g) => serde_json::json!({ "gradient": g }).serialize(s),
            Fill::Pattern(p) => serde_json::json!({ "pattern": p }).serialize(s),
            Fill::Background => serde_json::json!({ "background": true }).serialize(s),
            Fill::Other(kind) => serde_json::json!({ "kind": kind }).serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for Fill {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        if let Some(kind) = v.get("kind").and_then(serde_json::Value::as_str) {
            return Ok(Fill::Other(kind.into()));
        }
        Fill::from_value(&v).ok_or_else(|| D::Error::custom("a fill is {color}, {gradient} or {none: true}"))
    }
}

impl Fill {
    pub fn from_value(v: &serde_json::Value) -> Option<Fill> {
        // Shorthand: a colour alone (`"#102D39"`, `"accent1"`) is a solid fill, `"none"` no fill.
        if let serde_json::Value::String(s) = v {
            return if s.eq_ignore_ascii_case("none") { Some(Fill::None) } else { color_from_value(v).map(Fill::Solid) };
        }
        if v.get("none").and_then(serde_json::Value::as_bool) == Some(true) {
            return Some(Fill::None);
        }
        if v.get("background").and_then(serde_json::Value::as_bool) == Some(true) {
            return Some(Fill::Background);
        }
        if let Some(p) = v.get("pattern") {
            let preset = p.get("preset")?.as_str()?;
            crate::drawingml::is_pattern_preset(preset).then_some(())?;
            return Some(Fill::Pattern(PatternFill {
                preset: preset.to_owned(),
                fg: color_from_value(p.get("fg")?)?,
                bg: color_from_value(p.get("bg")?)?,
            }));
        }
        if let Some(g) = v.get("gradient") {
            let stops = g
                .get("stops")?
                .as_array()?
                .iter()
                .map(|st| Some(GradientStop { pos: st.get("position")?.as_f64()?, color: color_from_value(st.get("color")?)? }))
                .collect::<Option<Vec<_>>>()?;
            let angle = match g.get("angle") {
                None => 0.0,
                Some(a) => a.as_f64()?,
            };
            let path = match g.get("path") {
                None | Some(serde_json::Value::Null) => None,
                Some(p) => Some(p.as_str()?.to_string()),
            };
            let g = Gradient { stops, angle: angle.rem_euclid(360.0), path };
            return g.is_valid().then_some(Fill::Gradient(g));
        }
        v.get("color").and_then(color_from_value).map(Fill::Solid)
    }
}

/// An outline (DR7). `none` hides it; otherwise unset members are inherited.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Stroke {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub none: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default, deserialize_with = "lenient::option")]
    pub color: Option<Color>,
    /// Points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// A preset dash (`solid`, `dash`, `shortDot`…).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dash: Option<String>,
    /// The line's ends: `flat`, `round` or `square`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cap: Option<crate::stored::LineCap>,
    /// Where segments meet: `round`, `bevel` or `miter`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub join: Option<crate::stored::LineJoin>,
    /// The arrowhead at the start and at the end (`{kind, width?, length?}`, the stored
    /// `office.Stroke.End`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<crate::stored::LineEnd>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tail: Option<crate::stored::LineEnd>,
}

/// The preset dashes.
pub const DASHES: [&str; 11] =
    ["solid", "dot", "dash", "longDash", "dashDot", "longDashDot", "longDashDotDot", "shortDash", "shortDot", "shortDashDot", "shortDashDotDot"];

/// A text body (DR8). A member this description does not name is refused, not ignored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TextBody {
    pub paragraphs: Vec<Paragraph>,
    /// Where the text sits up and down in its box.
    pub vertical_align: VerticalAlign,
    /// Left, top, right, bottom, points; written and read as `{left, top, right, bottom}`
    /// (`office.Sides`), a side left out 0.
    #[serde(deserialize_with = "insets", serialize_with = "insets_out")]
    pub insets: [f64; 4],
    pub wrap: bool,
    pub autofit: Autofit,
    /// Art text's preset text warp (DR26); `None` for unbent text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warp: Option<Warp>,
    /// Which way the text runs (`vertical`, `stacked`…, the stored words); `None`: horizontal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_direction: Option<crate::stored::TextDirection>,
    /// The number of text columns, 1 to 16; `None`: one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    /// The space between text columns, points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column_spacing: Option<f64>,
}

fn insets<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[f64; 4], D::Error> {
    match crate::sides::Sides::deserialize(d) {
        Ok(sides) => Ok(sides.to_array().map(|side| side.unwrap_or(0.0))),
        Err(_) => Err(serde::de::Error::custom("insets are {left, top, right, bottom} in points (each optional, 0 when left out)")),
    }
}

fn insets_out<S: Serializer>(insets: &[f64; 4], s: S) -> Result<S::Ok, S::Error> {
    crate::sides::Sides::from_array(insets.map(Some)).serialize(s)
}

/// A preset text warp (`a:prstTxWarp`, DR26): its name and adjust values by guide name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Warp {
    pub preset: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub adjust: BTreeMap<String, f64>,
}

impl Default for TextBody {
    fn default() -> Self {
        // DrawingML's defaults: 0.1" left and right, 0.05" top and bottom, wrapped.
        TextBody {
            paragraphs: Vec::new(),
            vertical_align: VerticalAlign::Top,
            insets: [7.2, 3.6, 7.2, 3.6],
            wrap: true,
            autofit: Autofit::None,
            warp: None,
            text_direction: None,
            columns: None,
            column_spacing: None,
        }
    }
}

impl TextBody {
    /// One paragraph per line of `text` (`\n`), each a single run.
    pub fn plain(text: &str) -> Self {
        TextBody {
            paragraphs: text
                .split('\n')
                .map(|line| Paragraph { runs: vec![Run { text: line.into(), ..Default::default() }], ..Default::default() })
                .collect(),
            ..Default::default()
        }
    }
    /// The text, paragraphs joined by `\n`.
    pub fn text(&self) -> String {
        self.paragraphs.iter().map(|p| p.runs.iter().map(|r| r.text.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }
}

/// A paragraph (DR8), in the stored words and types: its alignment (`align`, and for a justified
/// paragraph its last line `alignLast` and its means `justifyBy`), its indents (`indentLeft`,
/// `indentRight`, `indentFirstLine`, points), its spacing (`lineSpacing`, `spaceBefore`,
/// `spaceAfter`: [`Spacing`]), its bullet or numbering (`bullet`) and list `level` (0 to 8), and its
/// runs. A member this description does not name is refused, not ignored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Paragraph {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align_last: Option<AlignLast>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub justify_by: Option<JustifyBy>,
    /// Points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_left: Option<f64>,
    /// Points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_right: Option<f64>,
    /// The first line's indent from the left indent, points (negative: hanging).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_first_line: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "crate::stored::read_line_spacing")]
    pub line_spacing: Option<Spacing>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "crate::stored::read_gap")]
    pub space_before: Option<Spacing>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "crate::stored::read_gap")]
    pub space_after: Option<Spacing>,
    /// A bullet character, an automatic number, or `{"kind": "none"}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bullet: Option<Bullet>,
    /// The bullet's colour; left out: the text's.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default, deserialize_with = "lenient::option")]
    pub bullet_color: Option<Color>,
    /// The bullet's size as a fraction of the text's; left out: the text's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bullet_size: Option<f64>,
    /// The paragraph runs right to left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_to_left: Option<bool>,
    /// The list level, 0 to 8; a description leaves out 0, and a write that leaves it out keeps
    /// the paragraph's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    pub runs: Vec<Run>,
}

/// The members a text object of the drawing description takes ([`TextBody`]), in the order a
/// listing names them: the stored text body's members a command does not take (`rotation`,
/// `horizontalCenter`, `listStyle`, …) are not among them.
pub const TEXT_BODY_MEMBERS: [&str; 9] =
    ["paragraphs", "verticalAlign", "insets", "wrap", "autofit", "warp", "textDirection", "columns", "columnSpacing"];

/// The members a paragraph of the drawing description takes ([`Paragraph`]), in the order a
/// listing names them.
pub const PARAGRAPH_MEMBERS: [&str; 15] = [
    "runs",
    "align",
    "alignLast",
    "justifyBy",
    "indentLeft",
    "indentRight",
    "indentFirstLine",
    "lineSpacing",
    "spaceBefore",
    "spaceAfter",
    "bullet",
    "bulletColor",
    "bulletSize",
    "rightToLeft",
    "level",
];

/// The members a run of the drawing description takes ([`Run`]), in the order a listing names
/// them.
pub const RUN_MEMBERS: [&str; 20] = [
    "text",
    "fontFamily",
    "fontFamilyEastAsian",
    "fontFamilyComplexScript",
    "themeFont",
    "themeFontEastAsian",
    "themeFontComplexScript",
    "fontSize",
    "bold",
    "italic",
    "underline",
    "color",
    "strikethrough",
    "baseline",
    "highlight",
    "caps",
    "spacing",
    "stroke",
    "effects",
    "link",
];

/// A run (DR8). A member this description does not name is refused, not ignored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Run {
    pub text: String,
    /// The Latin font family; a theme font is `theme_font`, never a family (`+mn-lt`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    /// The East Asian font family (Chinese, Japanese and Korean text), as stored; a theme font is
    /// `theme_font_east_asian`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family_east_asian: Option<String>,
    /// The complex script font family (Arabic, Hebrew, Thai… text), as stored; a theme font is
    /// `theme_font_complex_script`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family_complex_script: Option<String>,
    /// The theme font of Latin text, as stored (`themeFont`: `major`, `minor`, `minorEastAsian`…);
    /// not with `font_family`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_font: Option<crate::stored::ThemeFontWord>,
    /// The theme font of East Asian text, as stored (`themeFontEastAsian`: `major`, `minor`,
    /// `minorLatin`…); not with `font_family_east_asian`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_font_east_asian: Option<crate::stored::ThemeFontWord>,
    /// The theme font of complex script text, as stored (`themeFontComplexScript`: `major`,
    /// `minor`, `minorEastAsian`…); not with `font_family_complex_script`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_font_complex_script: Option<crate::stored::ThemeFontWord>,
    /// Points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    /// The underline, one word (`single`, `double`, `none`…; [`crate::stored::Underline`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<crate::stored::Underline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default, deserialize_with = "lenient::option")]
    pub color: Option<Color>,
    /// `none`, `single` or `double`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<crate::stored::Strikethrough>,
    /// The baseline's shift as a fraction of the size (0.3: superscript, -0.25: subscript).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<f64>,
    /// The highlight behind the characters, a colour object.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default, deserialize_with = "lenient::option")]
    pub highlight: Option<Color>,
    /// `none`, `small` or `all` capitals.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caps: Option<crate::stored::Caps>,
    /// Extra space between characters, points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing: Option<f64>,
    /// The glyphs' outline, a stroke as stored (`office.Stroke`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<crate::stored::Line>,
    /// The glyphs' effects (a shadow, a glow), as stored (`office.Effects`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effects: Option<crate::stored::Effects>,
    /// The run's hyperlink, as stored (`office.Hyperlink`): some words of a text linked to a web
    /// address, a slide, a page or a place, without a caret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<crate::stored::Hyperlink>,
}

/// A paragraph's alignment, its last line and its means: the stored types, so a description
/// writes back as it was read.
pub use crate::stored::{Align, AlignLast, Bullet, JustifyBy, Spacing};

/// Where text sits up and down in its box (DR8).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerticalAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

/// How text and its box fit each other (DR8), told apart by `kind`: `{"kind":"none"}`,
/// `{"kind":"resize"}`, or `{"kind":"shrink", "fontScale"?, "lineSpacingReduction"?}`. The one
/// form a stored text body, a description and a command's `text` all use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "AutofitRepr", into = "AutofitRepr")]
pub enum Autofit {
    /// Neither changes.
    #[default]
    None,
    /// The text shrinks to the box: its font sizes scaled by `font_scale` (a ratio from
    /// [`Autofit::MIN_FONT_SCALE`] to 1) and its line spacing reduced by `line_spacing_reduction`
    /// (a ratio from 0 to 1), as last laid out.
    Shrink { font_scale: f64, line_spacing_reduction: f64 },
    /// The box grows or shrinks to its text.
    Resize,
}

impl Autofit {
    /// Shrinking text before it is laid out: no scale, no reduction.
    pub const SHRINK: Autofit = Autofit::Shrink { font_scale: 1.0, line_spacing_reduction: 0.0 };
    /// The smallest font scale: DrawingML's 1%.
    pub const MIN_FONT_SCALE: f64 = 0.01;

    /// The words of `kind`.
    pub const KINDS: [&'static str; 3] = ["none", "shrink", "resize"];

    /// DrawingML's element for this autofit by its local name (`noAutofit`, `normAutofit`,
    /// `spAutoFit`), with `normAutofit`'s `fontScale` and `lnSpcReduction` in DrawingML's
    /// thousandths of a percent, each left out at its default (100% and 0).
    pub fn ooxml(&self) -> (&'static str, Vec<(&'static str, i64)>) {
        match *self {
            Autofit::None => ("noAutofit", Vec::new()),
            Autofit::Resize => ("spAutoFit", Vec::new()),
            Autofit::Shrink { font_scale, line_spacing_reduction } => {
                let scale = to_percent_thousandths(font_scale.clamp(Self::MIN_FONT_SCALE, 1.0));
                let reduction = to_percent_thousandths(line_spacing_reduction.clamp(0.0, 1.0));
                let mut attributes = Vec::new();
                if scale != 100_000 {
                    attributes.push(("fontScale", scale));
                }
                if reduction != 0 {
                    attributes.push(("lnSpcReduction", reduction));
                }
                ("normAutofit", attributes)
            }
        }
    }

    /// The autofit a `bodyPr` child names by its local name, `normAutofit`'s attributes read
    /// through `attribute` (thousandths of a percent, or a percentage such as `62.5%`) and kept
    /// within their ranges; `None` for an element that is no autofit.
    pub fn from_ooxml<'a>(local: &str, attribute: impl Fn(&str) -> Option<&'a str>) -> Option<Autofit> {
        let ratio = |name: &str| attribute(name).and_then(from_percent);
        match local {
            "noAutofit" => Some(Autofit::None),
            "spAutoFit" => Some(Autofit::Resize),
            "normAutofit" => Some(Autofit::Shrink {
                font_scale: ratio("fontScale").unwrap_or(1.0).clamp(Self::MIN_FONT_SCALE, 1.0),
                line_spacing_reduction: ratio("lnSpcReduction").unwrap_or(0.0).clamp(0.0, 1.0),
            }),
            _ => None,
        }
    }
}

/// A ratio in DrawingML's thousandths of a percent (`ST_Percentage`).
fn to_percent_thousandths(ratio: f64) -> i64 {
    (ratio * 100_000.0).round() as i64
}

/// A DrawingML percentage as a ratio: thousandths of a percent (`62500`) or a percentage
/// (`62.5%`).
fn from_percent(text: &str) -> Option<f64> {
    let text = text.trim();
    let ratio = match text.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f64>().ok()? / 100.0,
        None => text.parse::<f64>().ok()? / 100_000.0,
    };
    ratio.is_finite().then_some(ratio)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum AutofitKind {
    None,
    Shrink,
    Resize,
}

/// An autofit as written: its `kind`, and a shrink's members.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AutofitRepr {
    kind: AutofitKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    font_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line_spacing_reduction: Option<f64>,
}

impl From<Autofit> for AutofitRepr {
    fn from(autofit: Autofit) -> AutofitRepr {
        match autofit {
            Autofit::None => AutofitRepr { kind: AutofitKind::None, font_scale: None, line_spacing_reduction: None },
            Autofit::Resize => AutofitRepr { kind: AutofitKind::Resize, font_scale: None, line_spacing_reduction: None },
            Autofit::Shrink { font_scale, line_spacing_reduction } => AutofitRepr {
                kind: AutofitKind::Shrink,
                font_scale: (font_scale != 1.0).then_some(font_scale),
                line_spacing_reduction: (line_spacing_reduction != 0.0).then_some(line_spacing_reduction),
            },
        }
    }
}

impl TryFrom<AutofitRepr> for Autofit {
    type Error = String;
    fn try_from(r: AutofitRepr) -> Result<Autofit, String> {
        match r.kind {
            AutofitKind::Shrink => {
                let font_scale = r.font_scale.unwrap_or(1.0);
                let line_spacing_reduction = r.line_spacing_reduction.unwrap_or(0.0);
                if !(Autofit::MIN_FONT_SCALE..=1.0).contains(&font_scale) {
                    return Err(format!("`fontScale` is a ratio from {} to 1, not {font_scale}", Autofit::MIN_FONT_SCALE));
                }
                if !(0.0..=1.0).contains(&line_spacing_reduction) {
                    return Err(format!("`lineSpacingReduction` is a ratio from 0 to 1, not {line_spacing_reduction}"));
                }
                Ok(Autofit::Shrink { font_scale, line_spacing_reduction })
            }
            _ if r.font_scale.is_some() || r.line_spacing_reduction.is_some() => {
                Err("`fontScale` and `lineSpacingReduction` go with `\"kind\": \"shrink\"`".into())
            }
            AutofitKind::None => Ok(Autofit::None),
            AutofitKind::Resize => Ok(Autofit::Resize),
        }
    }
}

/// Describes several objects at once (a selection, DR10): every member whose values differ
/// becomes `{"mixed": true}`; `id` lists the ids.
pub fn describe_many(objects: &[DrawingObject]) -> serde_json::Value {
    let values: Vec<serde_json::Value> = objects.iter().filter_map(|o| serde_json::to_value(o).ok()).collect();
    let Some((first, rest)) = values.split_first() else { return serde_json::Value::Null };
    let mut out = serde_json::Map::new();
    let keys: std::collections::BTreeSet<&String> = values.iter().filter_map(|v| v.as_object()).flat_map(|o| o.keys()).collect();
    for key in keys {
        if key == "id" {
            continue;
        }
        let a = first.get(key);
        let same = rest.iter().all(|v| v.get(key) == a);
        out.insert(key.clone(), if same { a.cloned().unwrap_or(serde_json::Value::Null) } else { serde_json::json!({ "mixed": true }) });
    }
    out.insert("ids".into(), objects.iter().map(|o| serde_json::Value::String(o.id.clone())).collect());
    serde_json::Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The member lists name exactly what a paragraph and a run take.
    #[test]
    fn the_member_lists_are_the_members() {
        let paragraph = Paragraph {
            align: Some(Align::Left),
            align_last: Some(AlignLast::Center),
            justify_by: Some(JustifyBy::Character),
            indent_left: Some(1.0),
            indent_right: Some(1.0),
            indent_first_line: Some(1.0),
            line_spacing: Some(Spacing::Lines { value: 1.0 }),
            space_before: Some(Spacing::Auto),
            space_after: Some(Spacing::Auto),
            bullet: Some(Bullet::None),
            bullet_color: Some(Color::theme(SchemeSlot::Accent3)),
            bullet_size: Some(0.8),
            right_to_left: Some(false),
            level: Some(1),
            runs: vec![Run {
                text: "a".into(),
                font_family: Some("Inter".into()),
                font_family_east_asian: Some("Noto Sans SC".into()),
                font_family_complex_script: Some("Noto Naskh Arabic".into()),
                theme_font: Some(crate::stored::ThemeFontWord::Minor),
                theme_font_east_asian: Some(crate::stored::ThemeFontWord::Minor),
                theme_font_complex_script: Some(crate::stored::ThemeFontWord::Major),
                font_size: Some(9.0),
                bold: Some(true),
                italic: Some(true),
                underline: Some(crate::stored::Underline::Single),
                color: Some(Color::theme(SchemeSlot::Accent1)),
                strikethrough: Some(crate::stored::Strikethrough::Double),
                baseline: Some(0.3),
                highlight: Some(Color::theme(SchemeSlot::Accent2)),
                caps: Some(crate::stored::Caps::Small),
                spacing: Some(1.5),
                stroke: Some(crate::stored::Line { width: Some(0.5), ..Default::default() }),
                effects: Some(crate::stored::Effects { soft_edge: Some(1.0), ..Default::default() }),
                link: Some(crate::stored::Hyperlink::url("https://example.com")),
            }],
        };
        let value = serde_json::to_value(&paragraph).unwrap();
        let keys =
            |value: &serde_json::Value| value.as_object().map(|o| o.keys().cloned().collect::<std::collections::BTreeSet<_>>()).unwrap_or_default();
        assert_eq!(keys(&value), PARAGRAPH_MEMBERS.iter().map(|k| k.to_string()).collect());
        assert_eq!(keys(&value["runs"][0]), RUN_MEMBERS.iter().map(|k| k.to_string()).collect());
    }

    #[test]
    fn plain_words_and_other_inset_shapes_read() {
        let body: TextBody = serde_json::from_value(json!({"verticalAlign": "bottom", "insets": {"left": 10, "right": 10}})).unwrap();
        assert_eq!((body.vertical_align, body.insets), (VerticalAlign::Bottom, [10.0, 0.0, 10.0, 0.0]));
        // Four sides have one form, by name: no number for all four, no array.
        for other in [json!(4), json!([4, 4, 4, 4])] {
            assert!(serde_json::from_value::<TextBody>(json!({"verticalAlign": "center", "insets": other})).is_err(), "{other}");
        }
        assert_eq!(serde_json::to_value(&body).unwrap()["insets"], json!({"left": 10.0, "top": 0.0, "right": 10.0, "bottom": 0.0}));
        let p: Paragraph = serde_json::from_value(json!({"align": "left", "runs": []})).unwrap();
        assert_eq!(p.align, Some(Align::Left));
        assert_eq!(serde_json::to_value(Align::Left).unwrap(), json!("left"), "written in full");
        // A file format's short names are not words of the description.
        for short in ["b", "t", "ctr", "middle"] {
            assert!(serde_json::from_value::<TextBody>(json!({"verticalAlign": short})).is_err(), "{short}");
        }
        for short in ["l", "ctr", "just", "dist", "justLow", "distributed", "justifyLow"] {
            assert!(serde_json::from_value::<Paragraph>(json!({"align": short, "runs": []})).is_err(), "{short}");
        }
        let p: Paragraph = serde_json::from_value(json!({"align": "justify", "alignLast": "justify", "justifyBy": "character", "runs": []})).unwrap();
        assert_eq!((p.align, p.align_last, p.justify_by), (Some(Align::Justify), Some(AlignLast::Justify), Some(JustifyBy::Character)));
        let p: Paragraph = serde_json::from_value(json!({"align": "auto", "runs": []})).unwrap();
        assert_eq!(p.align, Some(Align::Auto));
    }

    #[test]
    fn a_colour_alone_is_a_solid_fill() {
        assert_eq!(Fill::from_value(&serde_json::json!("#102D39")), Fill::from_value(&serde_json::json!({"color": "#102D39"})));
        assert!(matches!(Fill::from_value(&serde_json::json!("accent1")), Some(Fill::Solid(_))));
        assert!(matches!(Fill::from_value(&serde_json::json!("none")), Some(Fill::None)));
        assert!(Fill::from_value(&serde_json::json!("not a colour")).is_none());
    }

    #[test]
    fn the_spec_example_reads_and_writes_back() {
        let v = json!({
          "id": "s-12",
          "kind": "shape",
          "frame": { "x": 72, "y": 144, "width": 216, "height": 108 },
          "placement": { "kind": "slide" },
          "geometry": { "preset": "ellipse", "adjust": {} },
          "fill": { "color": { "rgb": "#5645D4" } },
          "stroke": { "color": { "theme": "accent1", "mods": [{"kind":"luminanceMultiply","amount":0.75}] }, "width": 1.0 },
          "text": { "paragraphs": [{ "align": "center", "runs": [{ "text": "Q3", "fontSize": 18.0, "bold": true }] }], "verticalAlign": "center", "insets": { "left": 7.2, "top": 3.6, "right": 7.2, "bottom": 3.6 } }
        });
        let o: DrawingObject = serde_json::from_value(v).unwrap();
        assert_eq!(o.fill, Some(Fill::Solid(Color::rgb(Rgb(0x56, 0x45, 0xD4)))));
        assert_eq!(o.stroke.as_ref().unwrap().color.as_ref().unwrap().mods, vec![ColorMod::LumMod(75_000)]);
        assert_eq!(o.text.as_ref().unwrap().text(), "Q3");
        assert_eq!((o.frame.width, o.frame.height), (216.0, 108.0));
        assert_eq!(o.text.as_ref().unwrap().vertical_align, VerticalAlign::Center);
        let back = serde_json::to_value(&o).unwrap();
        let again: DrawingObject = serde_json::from_value(back).unwrap();
        assert_eq!(o, again);
    }

    #[test]
    fn placement_keeps_kit_members() {
        let p: Placement = serde_json::from_value(json!({ "kind": "cell", "mode": "moveAndSize", "from": "B2" })).unwrap();
        assert_eq!(p.kind, PlacementKind::Cell);
        assert_eq!(serde_json::to_value(&p).unwrap(), json!({ "kind": "cell", "mode": "moveAndSize", "from": "B2" }));
    }

    #[test]
    fn colors_from_commands() {
        assert_eq!(color_from_value(&json!("#ff0000")), Some(Color::rgb(Rgb(255, 0, 0))));
        assert_eq!(color_from_value(&json!("accent2")), Some(Color::theme(SchemeSlot::Accent2)));
        assert_eq!(color_from_value(&json!("magenta")), None);
        assert_eq!(color_from_value(&json!({ "theme": "accent9" })), None);
        assert_eq!(color_from_value(&json!({ "rgb": "#000000", "alpha": 2.0 })), None);
        assert_eq!(color_from_value(&json!({ "rgb": "#000000", "alpha": -0.5 })), None);
        assert_eq!(color_from_value(&json!({ "rgb": "#000000", "alpha": "0.5" })), None);
        let e = parse_color(&json!({ "rgb": "#000000", "alpha": 2.0 })).unwrap_err();
        assert!(e.contains("alpha"), "{e}");
        assert!(serde_json::from_value::<Color>(json!({ "rgb": "#000000", "alpha": 2.0 })).is_err());
        assert!(serde_json::from_value::<Color>(json!({ "rgb": "#000000", "alpha": -0.5 })).is_err());
        assert_eq!(serde_json::from_value::<Color>(json!({ "rgb": "#000000", "alpha": 1.0 })).unwrap(), Color::rgb(Rgb(0, 0, 0)));
        assert!(parse_color(&json!({ "rgb": "#000000", "theme": "accent1" })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "alpah": 0.5 })).is_err());
        assert!(parse_color(&json!({ "auto": true })).is_err());
        assert!(parse_color(&json!({ "auto": true, "alpha": 0.5 })).is_err());
        assert!(parse_color(&json!({ "auto": true, "mods": [{"kind":"luminanceMultiply","amount":0.5}] })).is_err());
        assert_eq!(Fill::from_value(&json!({ "none": true })), Some(Fill::None));
    }

    #[test]
    fn colour_transforms_take_fractions() {
        let c = color_from_value(&json!({ "theme": "accent1", "mods": [{"kind":"luminanceMultiply","amount":0.75}, {"kind":"hueOffset","amount":-30}, {"kind":"complement"}] })).unwrap();
        assert_eq!(c.mods, vec![ColorMod::LumMod(75_000), ColorMod::HueOff(-1_800_000), ColorMod::Comp]);
        assert_eq!(
            serde_json::to_value(&c).unwrap(),
            json!({ "theme": "accent1", "mods": [{"kind":"luminanceMultiply","amount":0.75}, {"kind":"hueOffset","amount":-30.0}, {"kind":"complement"}] })
        );
        // A value in DrawingML's unit is refused, with the range.
        let e = parse_color(&json!({ "theme": "accent1", "mods": [{"kind":"luminanceMultiply","amount":75000}] })).unwrap_err();
        assert!(e.contains("luminanceMultiply") && e.contains("0.75"), "{e}");
        assert!(parse_color(&json!({ "rgb": "#000000", "mods": [{"kind":"hueOffset","amount":400}] })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "mods": [{"kind":"complement","amount":0}] })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "mods": [["glow", 0.5]] })).is_err());
        // An `alpha` transform is the opacity: read into `alpha`, never written as a transform.
        let c = color_from_value(&json!({ "rgb": "#000000", "mods": [{ "kind": "opacity","amount":0.4 }] })).unwrap();
        assert_eq!((c.alpha, c.mods.len()), (Some(0.4), 0));
        assert_eq!(serde_json::to_value(&c).unwrap(), json!({ "rgb": "#000000", "alpha": 0.4 }));
        assert!(parse_color(&json!({ "rgb": "#000000", "alpha": 0.5, "mods": [{ "kind": "opacity","amount":0.4 }] })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "alpha": 1, "mods": [{ "kind": "opacity","amount":0.4 }] })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "mods": [{ "kind": "opacity","amount":0.4 }, { "kind": "opacity","amount":0.5 }] })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "mods": [{ "kind": "opacity","amount":1.5 }] })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "mods": [{ "kind": "opacity" }] })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "mods": [{ "kind": "tint","amount":1.5 }] })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "mods": [{"kind":"luminanceMultiply","amount":-0.5}] })).is_err());
        assert!(parse_color(&json!({ "rgb": "#000000", "mods": [{ "kind": "hue","amount":360 }] })).is_err());
        assert!(serde_json::from_value::<Color>(json!({ "rgb": "#000000", "mods": [{"kind":"luminanceOffset","amount":1.5}] })).is_err());
        // An opaque colour has no `alpha`.
        assert_eq!(color_from_value(&json!({ "rgb": "#000000", "alpha": 1 })), Some(Color::rgb(Rgb(0, 0, 0))));
    }

    #[test]
    fn a_colour_is_read_in_its_short_forms_anywhere() {
        let r: Run = serde_json::from_value(json!({ "text": "a", "color": "#C00000" })).unwrap();
        assert_eq!(r.color, Some(Color::rgb(Rgb(0xC0, 0, 0))));
        let r: Run = serde_json::from_value(json!({ "text": "a", "color": "accent2" })).unwrap();
        assert_eq!(r.color, Some(Color::theme(SchemeSlot::Accent2)));
        let r: Run = serde_json::from_value(json!({ "text": "a", "color": { "rgb": "#000000", "alpha": 0.5 } })).unwrap();
        assert_eq!(r.color.unwrap().alpha, Some(0.5));
        assert!(serde_json::from_value::<Run>(json!({ "text": "a", "color": "red" })).is_err());
    }

    #[test]
    fn gradients_have_two_to_ten_stops_in_order() {
        let g: Fill = serde_json::from_value(
            json!({ "gradient": { "stops": [{ "position": 0, "color": "#5645D4" }, { "position": 1, "color": { "theme": "accent2" } }], "angle": 450 } }),
        )
        .unwrap();
        let Fill::Gradient(ref gr) = g else { panic!("{g:?}") };
        assert_eq!((gr.stops.len(), gr.angle, gr.path.clone()), (2, 90.0, None));
        let back: Fill = serde_json::from_value(serde_json::to_value(&g).unwrap()).unwrap();
        assert_eq!(back, g);
        for bad in [
            json!({ "gradient": { "stops": [{ "position": 0, "color": "#000000" }] } }),
            json!({ "gradient": { "stops": [{ "position": 0.8, "color": "#000000" }, { "position": 0.2, "color": "#FFFFFF" }] } }),
            json!({ "gradient": { "stops": [{ "position": 0, "color": "#000000" }, { "position": 1, "color": "#FFFFFF" }], "path": "star" } }),
        ] {
            assert!(serde_json::from_value::<Fill>(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn adjust_values_follow_guide_names() {
        let g: Geometry = serde_json::from_value(json!({ "preset": "roundRect", "adjust": { "adj": 25000.0 } })).unwrap();
        assert_eq!(g.adjust_values(), vec![25000.0]);
        let g: Geometry = serde_json::from_value(json!({ "preset": "x", "adjust": { "adj2": 5.0, "bogus": 1.0, "adj0": 3.0 } })).unwrap();
        assert_eq!(g.adjust_values(), vec![0.0, 5.0]);
        // A gap takes the preset's default.
        let g: Geometry = serde_json::from_value(json!({ "preset": "rightArrow", "adjust": { "adj2": 40000.0 } })).unwrap();
        let defaults = crate::preset::info("rightArrow").unwrap().defaults;
        assert_eq!(g.adjust_values(), vec![defaults[0], 40000.0]);
    }

    #[test]
    fn a_selection_reports_mixed_values() {
        let a = DrawingObject { id: "1".into(), fill: Some(Fill::None), ..Default::default() };
        let b = DrawingObject { id: "2".into(), fill: Some(Fill::Solid(Color::theme(SchemeSlot::Accent1))), ..Default::default() };
        let d = describe_many(&[a, b]);
        assert_eq!(d["fill"], json!({ "mixed": true }));
        assert_eq!(d["kind"], json!("shape"));
        assert_eq!(d["ids"], json!(["1", "2"]));
    }
}
