// Copied from kition-sdk crates/kition-office-core/src/stored/text.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! T12: the text of a shape (DrawingML `a:txBody`), in the form `KitDrawing` (DR8, DR26, DR29)
//! describes `text`, with the frame's, the paragraphs' and the runs' other members added, the list
//! styles, hyperlinks, fields and breaks.
//!
//! A kit that keeps a paragraph's characters as KDM rich text stores each run property as a mark
//! of the paragraph's `text` field, under the member's name and with its value as written here
//! ([`RUN_MARKS`], [`RunProps::to_marks`], [`RunProps::from_marks`]), so doc, sheet and slide
//! declare the same marks with the same values.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::convert::ConvertError;
use super::effects::Effects;
use super::fill::Fill;
use super::line::Line;
use super::{is_false, join_paint, split_paint};
use crate::math::Math;
pub use crate::model::{Autofit, Warp};
use kition_kdm::color::Color;

// ---------------------------------------------------------------------------------------------
// The body

/// Where the text sits up and down in its box: at the top, the center or the bottom, or its lines
/// spread over the box's height (`justify`, `distributed`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerticalAlign {
    #[default]
    Top,
    Center,
    Bottom,
    #[serde(rename = "justify")]
    Justified,
    Distributed,
}

impl VerticalAlign {
    pub const ALL: [VerticalAlign; 5] =
        [VerticalAlign::Top, VerticalAlign::Center, VerticalAlign::Bottom, VerticalAlign::Justified, VerticalAlign::Distributed];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            VerticalAlign::Top => "top",
            VerticalAlign::Center => "center",
            VerticalAlign::Bottom => "bottom",
            VerticalAlign::Justified => "justify",
            VerticalAlign::Distributed => "distributed",
        }
    }

    /// Its DrawingML name (`ST_TextAnchoringType`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            VerticalAlign::Top => "t",
            VerticalAlign::Center => "ctr",
            VerticalAlign::Bottom => "b",
            VerticalAlign::Justified => "just",
            VerticalAlign::Distributed => "dist",
        }
    }

    /// The alignment a DrawingML `anchor` names.
    pub fn from_ooxml(name: &str) -> Option<VerticalAlign> {
        VerticalAlign::ALL.into_iter().find(|a| a.ooxml() == name)
    }
}

/// The way lines run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextDirection {
    #[default]
    Horizontal,
    /// Turned 90 degrees clockwise.
    Vertical,
    /// Turned 270 degrees.
    Vertical270,
    /// Letters stacked top to bottom.
    Stacked,
    /// Stacked, right to left.
    #[serde(rename = "stackedRightToLeft")]
    StackedRtl,
    /// East Asian vertical: CJK upright, Latin turned.
    EastAsianVertical,
    /// Mongolian vertical: columns left to right.
    MongolianVertical,
}

impl TextDirection {
    pub const ALL: [TextDirection; 7] = [
        TextDirection::Horizontal,
        TextDirection::Vertical,
        TextDirection::Vertical270,
        TextDirection::Stacked,
        TextDirection::StackedRtl,
        TextDirection::EastAsianVertical,
        TextDirection::MongolianVertical,
    ];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            TextDirection::Horizontal => "horizontal",
            TextDirection::Vertical => "vertical",
            TextDirection::Vertical270 => "vertical270",
            TextDirection::Stacked => "stacked",
            TextDirection::StackedRtl => "stackedRightToLeft",
            TextDirection::EastAsianVertical => "eastAsianVertical",
            TextDirection::MongolianVertical => "mongolianVertical",
        }
    }

    /// Its DrawingML name (`ST_TextVerticalType`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            TextDirection::Horizontal => "horz",
            TextDirection::Vertical => "vert",
            TextDirection::Vertical270 => "vert270",
            TextDirection::Stacked => "wordArtVert",
            TextDirection::StackedRtl => "wordArtVertRtl",
            TextDirection::EastAsianVertical => "eaVert",
            TextDirection::MongolianVertical => "mongolianVert",
        }
    }

    /// The direction a DrawingML `vert` names.
    pub fn from_ooxml(name: &str) -> Option<TextDirection> {
        TextDirection::ALL.into_iter().find(|d| d.ooxml() == name)
    }
}

/// The text of a shape: its paragraphs and how its frame lays them out. Every frame member is
/// optional: one left out is inherited (from the placeholder, the master, the kit's default) and
/// is described with its resolved value.
///
/// Written as `KitDrawing` writes `text`: `paragraphs`, `verticalAlign`, `insets` (`office.Sides`,
/// `{left?, top?, right?, bottom?}` with the sides that are set), `wrap`, `autofit`
/// (`{"kind": "none" | "shrink" | "resize"}`, a shrink with its `fontScale` and
/// `lineSpacingReduction`) and `warp`, then the other members (`textDirection`,
/// `rightToLeftColumns`). A member it does not name is refused. A file format's own settings (a
/// DrawingML body's `compatLnSpc`) are not members: a kit's codec keeps them for itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "BodyRepr", into = "BodyRepr")]
pub struct TextBody {
    pub paragraphs: Vec<Paragraph>,
    pub vertical_align: Option<VerticalAlign>,
    /// Left, top, right, bottom, points; a side `None` is inherited.
    pub insets: [Option<f64>; 4],
    /// Lines wrap at the box's width.
    pub wrap: Option<bool>,
    pub autofit: Option<Autofit>,
    /// Art text's preset warp (DR26).
    pub warp: Option<Warp>,
    /// The text block is centred left to right in the box.
    pub horizontal_center: Option<bool>,
    pub direction: Option<TextDirection>,
    /// Turns the text in its box, degrees clockwise.
    pub rotation: Option<f64>,
    /// The text stays upright when the shape turns.
    pub upright: Option<bool>,
    /// Columns of text, and the gap between them (points); right to left.
    pub columns: Option<u32>,
    pub column_spacing: Option<f64>,
    pub rtl_columns: Option<bool>,
    /// The body's own paragraph and run defaults by level (`a:lstStyle`).
    pub list_style: ListStyle,
    /// 3-D text kept as read: the scene (`a:scene3d`) and the extrusion (`a:sp3d` or
    /// `a:flatTx`), each inherited as a whole and written back unchanged.
    pub raw_scene3d: Option<String>,
    pub raw_text3d: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct BodyRepr {
    paragraphs: Vec<Paragraph>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vertical_align: Option<VerticalAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    insets: Option<crate::sides::Sides>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wrap: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    autofit: Option<Autofit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    warp: Option<Warp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    horizontal_center: Option<bool>,
    #[serde(rename = "textDirection", skip_serializing_if = "Option::is_none")]
    direction: Option<TextDirection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rotation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    upright: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    columns: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    column_spacing: Option<f64>,
    #[serde(rename = "rightToLeftColumns", skip_serializing_if = "Option::is_none")]
    rtl_columns: Option<bool>,
    #[serde(skip_serializing_if = "ListStyle::is_empty")]
    list_style: ListStyle,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_scene3d: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_text3d: Option<String>,
}

impl From<TextBody> for BodyRepr {
    fn from(b: TextBody) -> BodyRepr {
        let insets = Some(crate::sides::Sides::from_array(b.insets)).filter(|sides| !sides.is_empty());
        BodyRepr {
            paragraphs: b.paragraphs,
            vertical_align: b.vertical_align,
            insets,
            wrap: b.wrap,
            autofit: b.autofit,
            warp: b.warp,
            horizontal_center: b.horizontal_center,
            direction: b.direction,
            rotation: b.rotation,
            upright: b.upright,
            columns: b.columns,
            column_spacing: b.column_spacing,
            rtl_columns: b.rtl_columns,
            list_style: b.list_style,
            raw_scene3d: b.raw_scene3d,
            raw_text3d: b.raw_text3d,
        }
    }
}

impl TryFrom<BodyRepr> for TextBody {
    type Error = String;
    fn try_from(r: BodyRepr) -> Result<TextBody, String> {
        let insets = match r.insets {
            None => [None; 4],
            Some(sides) if sides.is_empty() => return Err("`insets` with no side set is left out".into()),
            Some(sides) => sides.to_array(),
        };
        Ok(TextBody {
            paragraphs: r.paragraphs,
            vertical_align: r.vertical_align,
            insets,
            wrap: r.wrap,
            autofit: r.autofit,
            warp: r.warp,
            horizontal_center: r.horizontal_center,
            direction: r.direction,
            rotation: r.rotation,
            upright: r.upright,
            columns: r.columns,
            column_spacing: r.column_spacing,
            rtl_columns: r.rtl_columns,
            list_style: r.list_style,
            raw_scene3d: r.raw_scene3d,
            raw_text3d: r.raw_text3d,
        })
    }
}

impl TextBody {
    /// DrawingML's insets when none are set: 0.1 inch left and right, 0.05 inch top and bottom.
    pub const DEFAULT_INSETS: [f64; 4] = [7.2, 3.6, 7.2, 3.6];

    /// One paragraph per line of `text` (`\n`), each one run without properties.
    pub fn plain(text: &str) -> TextBody {
        TextBody { paragraphs: text.split('\n').map(Paragraph::plain).collect(), ..Default::default() }
    }

    /// The text, paragraphs joined by `\n` (a break is `U+000B`).
    pub fn text(&self) -> String {
        self.paragraphs.iter().map(Paragraph::text).collect::<Vec<_>>().join("\n")
    }

    /// Whether no paragraph holds a character.
    pub fn is_empty(&self) -> bool {
        self.paragraphs.iter().all(Paragraph::is_empty)
    }

    /// The body without its paragraphs: the frame, its list style and 3-D text (what a kit keeps
    /// in a text body's register when its paragraphs are objects of their own).
    pub fn frame(&self) -> TextBody {
        TextBody { paragraphs: Vec::new(), ..self.clone() }
    }

    /// Fills the frame members not set from `parent` (the placeholder's or the master's body);
    /// the paragraphs are not touched. A list style inherits level by level.
    pub fn inherit(&mut self, parent: &TextBody) {
        self.vertical_align = self.vertical_align.or(parent.vertical_align);
        for (side, inherited) in self.insets.iter_mut().zip(parent.insets) {
            *side = side.or(inherited);
        }
        self.wrap = self.wrap.or(parent.wrap);
        self.autofit = self.autofit.or(parent.autofit);
        if self.warp.is_none() {
            self.warp.clone_from(&parent.warp);
        }
        self.horizontal_center = self.horizontal_center.or(parent.horizontal_center);
        self.direction = self.direction.or(parent.direction);
        self.rotation = self.rotation.or(parent.rotation);
        self.upright = self.upright.or(parent.upright);
        self.columns = self.columns.or(parent.columns);
        self.column_spacing = self.column_spacing.or(parent.column_spacing);
        self.rtl_columns = self.rtl_columns.or(parent.rtl_columns);
        self.list_style.inherit(&parent.list_style);
        if self.raw_scene3d.is_none() {
            self.raw_scene3d.clone_from(&parent.raw_scene3d);
        }
        if self.raw_text3d.is_none() {
            self.raw_text3d.clone_from(&parent.raw_text3d);
        }
    }

    /// The insets with the sides not set taken from DrawingML's defaults.
    pub fn resolved_insets(&self) -> [f64; 4] {
        let mut out = TextBody::DEFAULT_INSETS;
        for (o, side) in out.iter_mut().zip(self.insets) {
            if let Some(v) = side {
                *o = v;
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Paragraphs

/// A paragraph's alignment: `auto` follows the paragraph's direction (left, or right when `rtl`);
/// `justify` spreads every line but the last to both margins, the last one as [`AlignLast`] says,
/// by the means [`JustifyBy`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "String")]
pub enum Align {
    Auto,
    Left,
    Center,
    Right,
    Justify,
}

/// The words a paragraph alignment is written in, for error messages.
pub const ALIGN_WORDS: &str = "a paragraph's `align` is one of auto, left, center, right, justify (every line justified, the last one too: \
     {\"align\": \"justify\", \"alignLast\": \"justify\", \"justifyBy\": \"character\"}; with kashida: {\"align\": \"justify\", \"justifyBy\": \"kashida\"})";

impl Align {
    pub const ALL: [Align; 5] = [Align::Auto, Align::Left, Align::Center, Align::Right, Align::Justify];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            Align::Auto => "auto",
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
            Align::Justify => "justify",
        }
    }

    /// The alignment `name` names.
    pub fn parse(name: &str) -> Option<Align> {
        Align::ALL.into_iter().find(|a| a.name() == name)
    }
}

impl TryFrom<String> for Align {
    type Error = String;
    fn try_from(name: String) -> Result<Align, String> {
        Align::parse(&name).ok_or_else(|| format!("{ALIGN_WORDS}, not `{name}`"))
    }
}

/// How the last line of a justified paragraph (and a line before a break) is aligned, as CSS
/// `text-align-last`. Only a paragraph whose `align` is `justify` reads it; left out: as the
/// paragraph's direction starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "String")]
pub enum AlignLast {
    Left,
    Center,
    Right,
    Justify,
}

/// The words a last line's alignment is written in, for error messages.
pub const ALIGN_LAST_WORDS: &str = "a paragraph's `alignLast` is one of left, center, right, justify";

impl AlignLast {
    pub const ALL: [AlignLast; 4] = [AlignLast::Left, AlignLast::Center, AlignLast::Right, AlignLast::Justify];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            AlignLast::Left => "left",
            AlignLast::Center => "center",
            AlignLast::Right => "right",
            AlignLast::Justify => "justify",
        }
    }

    /// The alignment `name` names.
    pub fn parse(name: &str) -> Option<AlignLast> {
        AlignLast::ALL.into_iter().find(|a| a.name() == name)
    }
}

impl TryFrom<String> for AlignLast {
    type Error = String;
    fn try_from(name: String) -> Result<AlignLast, String> {
        AlignLast::parse(&name).ok_or_else(|| format!("{ALIGN_LAST_WORDS}, not `{name}`"))
    }
}

/// How a justified line is spread to both margins, as CSS `text-justify`: by widening the spaces
/// between words (`space`, the default), by spacing every character alike (`character`), or by
/// lengthening the joins of Arabic letters (`kashida`). Only a paragraph whose `align` is
/// `justify` reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "String")]
pub enum JustifyBy {
    #[default]
    Space,
    Character,
    Kashida,
}

/// The words a justification is written in, for error messages.
pub const JUSTIFY_BY_WORDS: &str = "a paragraph's `justifyBy` is one of space (the default), character, kashida";

impl JustifyBy {
    pub const ALL: [JustifyBy; 3] = [JustifyBy::Space, JustifyBy::Character, JustifyBy::Kashida];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            JustifyBy::Space => "space",
            JustifyBy::Character => "character",
            JustifyBy::Kashida => "kashida",
        }
    }

    /// The justification `name` names.
    pub fn parse(name: &str) -> Option<JustifyBy> {
        JustifyBy::ALL.into_iter().find(|j| j.name() == name)
    }
}

impl TryFrom<String> for JustifyBy {
    type Error = String;
    fn try_from(name: String) -> Result<JustifyBy, String> {
        JustifyBy::parse(&name).ok_or_else(|| format!("{JUSTIFY_BY_WORDS}, not `{name}`"))
    }
}

/// How characters of different sizes on one line line up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FontAlign {
    Auto,
    Top,
    Center,
    Baseline,
    Bottom,
}

impl FontAlign {
    pub const ALL: [FontAlign; 5] = [FontAlign::Auto, FontAlign::Top, FontAlign::Center, FontAlign::Baseline, FontAlign::Bottom];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            FontAlign::Auto => "auto",
            FontAlign::Top => "top",
            FontAlign::Center => "center",
            FontAlign::Baseline => "baseline",
            FontAlign::Bottom => "bottom",
        }
    }

    /// Its DrawingML name (`ST_TextFontAlignType`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            FontAlign::Auto => "auto",
            FontAlign::Top => "t",
            FontAlign::Center => "ctr",
            FontAlign::Baseline => "base",
            FontAlign::Bottom => "b",
        }
    }

    /// The alignment a DrawingML `fontAlgn` names.
    pub fn from_ooxml(name: &str) -> Option<FontAlign> {
        FontAlign::ALL.into_iter().find(|a| a.ooxml() == name)
    }
}

/// Line spacing, or space before or after a paragraph: a multiple of the line, written as the
/// number itself (`1.25`; 1 is single), an exact size, written `{"points": n}`, for line spacing
/// only a least size, written `{"atLeast": n}` (the line is n points high, or higher when its text
/// needs it), or, for space before or after only, the application's automatic space, written
/// `{"auto": true}`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spacing {
    Lines { value: f64 },
    Points { value: f64 },
    AtLeast { value: f64 },
    Auto,
}

/// The forms a line spacing is written in, for error messages.
pub const SPACING_FORMS: &str =
    "a line spacing is a number of lines (1.25; 1 is single), {\"points\": n} (exactly n pt) or {\"atLeast\": n} (at least n pt)";

/// The forms a space before or after a paragraph is written in, for error messages.
pub const GAP_FORMS: &str = "a space before or after a paragraph is a number of lines (0.5), {\"points\": n} (exactly n pt) or {\"auto\": true} (the application's automatic space)";

impl Serialize for Spacing {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Spacing::Lines { value } => s.serialize_f64(*value),
            Spacing::Points { value } => serde_json::json!({ "points": value }).serialize(s),
            Spacing::AtLeast { value } => serde_json::json!({ "atLeast": value }).serialize(s),
            Spacing::Auto => serde_json::json!({ "auto": true }).serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for Spacing {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        let v = Value::deserialize(d)?;
        let wrong = || D::Error::custom(format!("{SPACING_FORMS}, not {v}"));
        let finite = |n: Option<f64>| n.filter(|n| n.is_finite()).ok_or_else(wrong);
        match &v {
            Value::Number(n) => Ok(Spacing::Lines { value: finite(n.as_f64())? }),
            Value::Object(members) if members.len() == 1 && members.contains_key("points") => {
                Ok(Spacing::Points { value: finite(members["points"].as_f64())? })
            }
            Value::Object(members) if members.len() == 1 && members.contains_key("atLeast") => {
                Ok(Spacing::AtLeast { value: finite(members["atLeast"].as_f64())? })
            }
            Value::Object(members) if members.len() == 1 && members.get("auto") == Some(&Value::Bool(true)) => Ok(Spacing::Auto),
            _ => Err(wrong()),
        }
    }
}

/// Reads a line spacing: a [`Spacing`] that is not `{"auto": true}`.
/// Reads a line spacing (`lineSpacing`) as stored: for the drawing description's paragraph.
pub fn read_line_spacing<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Spacing>, D::Error> {
    line_spacing(d)
}

/// Reads a space before or after a paragraph (`spaceBefore`, `spaceAfter`) as stored: for the
/// drawing description's paragraph, which takes the same forms.
pub fn read_gap<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Spacing>, D::Error> {
    gap(d)
}

fn line_spacing<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Spacing>, D::Error> {
    use serde::de::Error as _;
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    match serde_json::from_value::<Spacing>(v.clone()) {
        Ok(Spacing::Auto) | Err(_) => Err(D::Error::custom(format!("{SPACING_FORMS}, not {v}"))),
        Ok(spacing) => Ok(Some(spacing)),
    }
}

/// Reads a space before or after a paragraph: a [`Spacing`] that is not `{"atLeast": n}`.
/// (A line spacing that is `{"auto": true}` is refused where it is read: [`line_spacing`].)
fn gap<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Spacing>, D::Error> {
    use serde::de::Error as _;
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    match serde_json::from_value::<Spacing>(v.clone()) {
        Ok(Spacing::AtLeast { .. }) | Err(_) => Err(D::Error::custom(format!("{GAP_FORMS}, not {v}"))),
        Ok(spacing) => Ok(Some(spacing)),
    }
}

/// A paragraph's bullet. Tagged by `kind`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "kind")]
pub enum Bullet {
    /// No bullet (overrides an inherited one).
    None,
    /// A character.
    #[serde(rename = "character")]
    Char {
        #[serde(rename = "character")]
        char: String,
    },
    /// An automatic number in a numbering style named in plain words (`arabicPeriod`,
    /// `upperRomanPeriod`, `lowerLetterParenRight`…, [`crate::drawingml::NUMBERING_STYLES`]),
    /// counting from `startAt` (default 1).
    #[serde(rename = "numbered")]
    AutoNum {
        #[serde(deserialize_with = "crate::drawingml::numbering_style")]
        scheme: String,
        #[serde(default = "one_u32", skip_serializing_if = "is_one_u32")]
        start_at: u32,
    },
    /// A picture, by the kit's media id.
    Picture { media: String },
}

fn one_u32() -> u32 {
    1
}

fn is_one_u32(v: &u32) -> bool {
    *v == 1
}

/// How a tab stop aligns the text after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TabAlign {
    #[default]
    Left,
    Center,
    Right,
    Decimal,
}

impl TabAlign {
    fn is_left(&self) -> bool {
        *self == TabAlign::Left
    }
}

/// A tab stop `pos` points from the paragraph's margin.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabStop {
    #[serde(rename = "position")]
    pub pos: f64,
    #[serde(default, skip_serializing_if = "TabAlign::is_left")]
    pub align: TabAlign,
}

/// A paragraph's properties (`a:pPr`). Every member is optional: one left out is inherited.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ParaProps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    /// A justified paragraph's last line; left out: as the paragraph's direction starts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align_last: Option<AlignLast>,
    /// How a justified paragraph's lines are spread; left out: `space`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub justify_by: Option<JustifyBy>,
    /// The paragraph's left and right indents, points, written `indentLeft` and `indentRight`.
    #[serde(rename = "indentLeft", skip_serializing_if = "Option::is_none")]
    pub margin_left: Option<f64>,
    #[serde(rename = "indentRight", skip_serializing_if = "Option::is_none")]
    pub margin_right: Option<f64>,
    /// The first line's indent from the left indent, points (negative: hanging), written
    /// `indentFirstLine`.
    #[serde(rename = "indentFirstLine", skip_serializing_if = "Option::is_none")]
    pub indent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "line_spacing")]
    pub line_spacing: Option<Spacing>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "gap")]
    pub space_before: Option<Spacing>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "gap")]
    pub space_after: Option<Spacing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bullet: Option<Bullet>,
    /// The bullet's font family; left out: the text's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bullet_font_family: Option<String>,
    /// The bullet's colour; left out: the text's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bullet_color: Option<Color>,
    /// The bullet's size as a fraction of the text's; left out: the text's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bullet_size: Option<f64>,
    /// The tab stops; an empty list clears inherited ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tabs: Option<Vec<TabStop>>,
    /// The distance between default tab stops, points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_tab: Option<f64>,
    /// Right to left, written `rightToLeft`.
    #[serde(rename = "rightToLeft", skip_serializing_if = "Option::is_none")]
    pub rtl: Option<bool>,
    /// How characters of different sizes line up, written `characterAlign`.
    #[serde(rename = "characterAlign", skip_serializing_if = "Option::is_none")]
    pub font_align: Option<FontAlign>,
    /// East Asian line breaking rules apply.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub east_asian_line_break: Option<bool>,
    /// A Latin word may break across lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latin_line_break: Option<bool>,
    /// Punctuation may hang past the line's end, written `hangingPunctuation`.
    #[serde(rename = "hangingPunctuation", skip_serializing_if = "Option::is_none")]
    pub hanging_punct: Option<bool>,
}

impl ParaProps {
    pub fn is_empty(&self) -> bool {
        *self == ParaProps::default()
    }

    /// Fills the members not set from `parent`. `align`, `alignLast` and `justifyBy` are one
    /// setting: they are inherited together when `align` is left out, and a paragraph that sets
    /// `align` inherits neither of the others.
    pub fn inherit(&mut self, parent: &ParaProps) {
        macro_rules! take {
            ($($f:ident),*) => { $( if self.$f.is_none() { self.$f.clone_from(&parent.$f); } )* };
        }
        if self.align.is_none() {
            take!(align, align_last, justify_by);
        }
        take!(
            margin_left,
            margin_right,
            indent,
            line_spacing,
            space_before,
            space_after,
            bullet,
            bullet_font_family,
            bullet_color,
            bullet_size,
            tabs,
            default_tab,
            rtl,
            font_align,
            east_asian_line_break,
            latin_line_break,
            hanging_punct
        );
    }
}

/// A paragraph: its properties (written as its own members, as `KitDrawing` writes `align`), its
/// outline level, its runs, and the run properties of its end mark (`endMarks`, what an empty
/// paragraph's caret types with).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paragraph {
    #[serde(flatten)]
    pub props: ParaProps,
    /// The outline level, 0 to 8.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub level: u8,
    #[serde(default)]
    pub runs: Vec<Run>,
    #[serde(rename = "endMarks", default, skip_serializing_if = "RunProps::is_empty")]
    pub end_props: RunProps,
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

impl Paragraph {
    /// One run of `text` without properties; no run when `text` is empty.
    pub fn plain(text: &str) -> Paragraph {
        Paragraph { runs: if text.is_empty() { Vec::new() } else { vec![Run::new(text)] }, ..Default::default() }
    }
    /// Its characters (a break is `U+000B`).
    pub fn text(&self) -> String {
        self.runs.iter().map(Run::content).collect()
    }
    pub fn is_empty(&self) -> bool {
        self.runs.iter().all(|r| r.content().is_empty())
    }
    /// The paragraph without its runs (what a kit keeps in a paragraph's register when its runs
    /// are the marks of a text field).
    pub fn without_runs(&self) -> Paragraph {
        Paragraph { runs: Vec::new(), ..self.clone() }
    }
}

// ---------------------------------------------------------------------------------------------
// Runs

/// An underline, written as one word in `underline` (`none`, `single`, `double`, `words`,
/// `wavyDouble`…, [`Underline::WORDS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "&'static str", try_from = "String")]
pub enum Underline {
    /// Not underlined (overrides an inherited underline).
    None,
    Single,
    /// Words only, not the spaces between them.
    Words,
    Double,
    Thick,
    Dotted,
    DottedThick,
    Dashed,
    DashedThick,
    LongDashed,
    LongDashedThick,
    DotDash,
    DotDashThick,
    DotDotDash,
    DotDotDashThick,
    Wavy,
    WavyThick,
    WavyDouble,
}

impl Underline {
    pub const ALL: [Underline; 18] = [
        Underline::None,
        Underline::Single,
        Underline::Words,
        Underline::Double,
        Underline::Thick,
        Underline::Dotted,
        Underline::DottedThick,
        Underline::Dashed,
        Underline::DashedThick,
        Underline::LongDashed,
        Underline::LongDashedThick,
        Underline::DotDash,
        Underline::DotDashThick,
        Underline::DotDotDash,
        Underline::DotDotDashThick,
        Underline::Wavy,
        Underline::WavyThick,
        Underline::WavyDouble,
    ];

    /// Its name, as stored (`none`, `single`, `double`, `wavyDouble`…).
    pub fn name(self) -> &'static str {
        match self {
            Underline::None => "none",
            Underline::Single => "single",
            Underline::Words => "words",
            Underline::Double => "double",
            Underline::Thick => "thick",
            Underline::Dotted => "dotted",
            Underline::DottedThick => "dottedThick",
            Underline::Dashed => "dashed",
            Underline::DashedThick => "dashedThick",
            Underline::LongDashed => "longDashed",
            Underline::LongDashedThick => "longDashedThick",
            Underline::DotDash => "dotDash",
            Underline::DotDashThick => "dotDashThick",
            Underline::DotDotDash => "dotDotDash",
            Underline::DotDotDashThick => "dotDotDashThick",
            Underline::Wavy => "wavy",
            Underline::WavyThick => "wavyThick",
            Underline::WavyDouble => "wavyDouble",
        }
    }

    pub fn parse(name: &str) -> Option<Underline> {
        Underline::ALL.into_iter().find(|u| u.name() == name)
    }

    /// Its DrawingML name (`ST_TextUnderlineType`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            Underline::None => "none",
            Underline::Single => "sng",
            Underline::Words => "words",
            Underline::Double => "dbl",
            Underline::Thick => "heavy",
            Underline::Dotted => "dotted",
            Underline::DottedThick => "dottedHeavy",
            Underline::Dashed => "dash",
            Underline::DashedThick => "dashHeavy",
            Underline::LongDashed => "dashLong",
            Underline::LongDashedThick => "dashLongHeavy",
            Underline::DotDash => "dotDash",
            Underline::DotDashThick => "dotDashHeavy",
            Underline::DotDotDash => "dotDotDash",
            Underline::DotDotDashThick => "dotDotDashHeavy",
            Underline::Wavy => "wavy",
            Underline::WavyThick => "wavyHeavy",
            Underline::WavyDouble => "wavyDbl",
        }
    }

    /// The underline a DrawingML `u` names.
    pub fn from_ooxml(name: &str) -> Option<Underline> {
        Underline::ALL.into_iter().find(|u| u.ooxml() == name)
    }

    /// The words `underline` takes.
    pub const WORDS: [&'static str; 18] = [
        "none",
        "single",
        "words",
        "double",
        "thick",
        "dotted",
        "dottedThick",
        "dashed",
        "dashedThick",
        "longDashed",
        "longDashedThick",
        "dotDash",
        "dotDashThick",
        "dotDotDash",
        "dotDotDashThick",
        "wavy",
        "wavyThick",
        "wavyDouble",
    ];
}

impl From<Underline> for &'static str {
    fn from(u: Underline) -> &'static str {
        u.name()
    }
}

impl TryFrom<String> for Underline {
    type Error = String;
    fn try_from(name: String) -> Result<Underline, String> {
        Underline::parse(&name).ok_or_else(|| format!("`underline` is one of {}, not `{name}`", Underline::WORDS.join(", ")))
    }
}

/// A line through the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Strikethrough {
    /// Not struck through (overrides an inherited one).
    None,
    Single,
    Double,
}

impl Strikethrough {
    pub const ALL: [Strikethrough; 3] = [Strikethrough::None, Strikethrough::Single, Strikethrough::Double];

    /// Its DrawingML name (`ST_TextStrikeType`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            Strikethrough::None => "noStrike",
            Strikethrough::Single => "sngStrike",
            Strikethrough::Double => "dblStrike",
        }
    }

    /// The line a DrawingML `strike` names.
    pub fn from_ooxml(name: &str) -> Option<Strikethrough> {
        Strikethrough::ALL.into_iter().find(|s| s.ooxml() == name)
    }
}

/// Capitals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Caps {
    /// As typed (overrides inherited capitals).
    None,
    Small,
    All,
}

/// A part's id as a hyperlink names it: `<kind>:<identity>`, the id the tools name the part by.
fn part_id<'de, D: serde::Deserializer<'de>>(d: D, kind: &str) -> Result<String, D::Error> {
    use serde::de::Error as _;
    let id = String::deserialize(d)?;
    match id.strip_prefix(kind).and_then(|rest| rest.strip_prefix(':')) {
        Some(identity) if !identity.is_empty() => Ok(id),
        _ => Err(D::Error::custom(format!("a link to a {kind} names it by its id, `{kind}:<id>` (`{kind}:257`), not `{id}`"))),
    }
}

fn slide_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    part_id(d, "slide")
}

fn page_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    part_id(d, "page")
}

fn sheet_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    part_id(d, "sheet")
}

/// What a hyperlink does when clicked (DrawingML `a:hlinkClick`). Tagged by `kind`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Action {
    /// Opens a web address or a file.
    Url {
        url: String,
    },
    /// Goes to a slide, by its part id (`slide:257`).
    Slide {
        #[serde(deserialize_with = "slide_id")]
        slide: String,
    },
    /// Goes to a page of this document, by its part id (`page:p12`).
    Page {
        #[serde(deserialize_with = "page_id")]
        page: String,
    },
    /// Goes to a place in this workbook: a sheet, by its part id (`sheet:2`), and cells of it (`A1`,
    /// `B2:C5`; left out: the sheet itself).
    Place {
        #[serde(deserialize_with = "sheet_id")]
        sheet: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<String>,
    },
    NextSlide,
    PreviousSlide,
    FirstSlide,
    LastSlide,
    EndShow,
    LastViewed,
    /// Starts a custom show, by name.
    CustomShow {
        name: String,
    },
    /// Starts a program.
    Program {
        path: String,
    },
    /// Plays the shape's media.
    PlayMedia,
}

/// A hyperlink: its action's members (tagged by `kind`), a tooltip and whether clicking it
/// highlights it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hyperlink {
    #[serde(flatten)]
    pub action: Action,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tooltip: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub highlight_click: bool,
}

impl Hyperlink {
    /// A link to `url`.
    pub fn url(url: &str) -> Hyperlink {
        Hyperlink { action: Action::Url { url: url.into() }, tooltip: String::new(), highlight_click: false }
    }
}

/// A run's properties (`a:rPr`). Every member is optional: one left out is inherited.
///
/// The text's paint is written `color` when it is one colour and `fill` otherwise (a gradient, a
/// picture, a pattern, none); an underline is one word in `underline` ([`Underline`]). A theme
/// font is `themeFont` (`major` or `minor`; `themeFontEastAsian`, `themeFontComplexScript` for the
/// other scripts; `minorEastAsian`… for another script's theme font), never a font family: in
/// memory it is the font family `+mj-lt`, `+mn-ea`…, as
/// the Office codecs read and write it, and the stored form converts. The language is `language`,
/// kerning `kerningFrom` and proofing `proofing` (`false`: not proofed). A file's proofing state
/// (`dirty`, `smtClean`) and input language (`altLang`) are not run properties: a kit's codec keeps
/// them for itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RunPropsRepr", into = "RunPropsRepr")]
pub struct RunProps {
    /// The Latin font family, or a theme font (`+mj-lt`, `+mn-lt`, stored as `themeFont`).
    pub font_family: Option<String>,
    /// The East Asian, complex script and symbol font families.
    pub font_family_east_asian: Option<String>,
    pub font_family_complex_script: Option<String>,
    pub font_family_symbol: Option<String>,
    /// Points.
    pub font_size: Option<f64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<Underline>,
    pub underline_color: Option<Color>,
    pub strikethrough: Option<Strikethrough>,
    /// The baseline's shift as a fraction of the size (0.3: superscript, -0.25: subscript).
    pub baseline: Option<f64>,
    pub caps: Option<Caps>,
    /// Extra space between characters, points.
    pub spacing: Option<f64>,
    /// Kerning from this size up, points (0: at every size).
    pub kern: Option<f64>,
    /// The glyphs' paint.
    pub fill: Option<Fill>,
    /// The glyphs' outline.
    pub stroke: Option<Line>,
    pub highlight: Option<Color>,
    pub link: Option<Hyperlink>,
    /// A BCP 47 language tag (`en-US`), stored as `language`.
    pub lang: Option<String>,
    /// The glyphs' effects; an empty set (`{}`) clears inherited ones.
    pub effects: Option<Effects>,
    /// Not proofed; stored as `proofing` (`false` when not proofed).
    pub no_proof: Option<bool>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RunPropsRepr {
    #[serde(skip_serializing_if = "Option::is_none")]
    font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_family_east_asian: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_family_complex_script: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    theme_font: Option<ThemeFontWord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    theme_font_east_asian: Option<ThemeFontWord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    theme_font_complex_script: Option<ThemeFontWord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_family_symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    underline: Option<Underline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    underline_color: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    strikethrough: Option<Strikethrough>,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    caps: Option<Caps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spacing: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kerning_from: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fill: Option<Fill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stroke: Option<Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    highlight: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<Hyperlink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effects: Option<Effects>,
    #[serde(skip_serializing_if = "Option::is_none")]
    proofing: Option<bool>,
}

/// A theme font as stored: the theme's heading (`major`) or body (`minor`) font for the member's
/// own script, or, for text of one script set in another script's theme font, that script's
/// (`minorEastAsian` in `themeFontComplexScript`: DrawingML's `<a:cs typeface="+mn-ea"/>`). The
/// member's own script is only ever `major` or `minor` (`themeFontEastAsian` is never
/// `minorEastAsian`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeFontWord {
    Major,
    Minor,
    MajorLatin,
    MinorLatin,
    MajorEastAsian,
    MinorEastAsian,
    MajorComplexScript,
    MinorComplexScript,
}

/// The words of `themeFont` (Latin text), `themeFontEastAsian` and `themeFontComplexScript`:
/// `major`, `minor`, and the other two scripts' theme fonts.
pub const THEME_FONT_WORDS: [&str; 6] = ["major", "minor", "majorEastAsian", "minorEastAsian", "majorComplexScript", "minorComplexScript"];
pub const THEME_FONT_EAST_ASIAN_WORDS: [&str; 6] = ["major", "minor", "majorLatin", "minorLatin", "majorComplexScript", "minorComplexScript"];
pub const THEME_FONT_COMPLEX_SCRIPT_WORDS: [&str; 6] = ["major", "minor", "majorLatin", "minorLatin", "majorEastAsian", "minorEastAsian"];

impl ThemeFontWord {
    /// The word of the theme font code `+mj-ea`, `+mn-lt`… (DrawingML's script part: `lt`, `ea`,
    /// `cs`) in the member for `own`'s script; `None` for a family that is no theme font code.
    pub fn of_code(family: &str, own: &str) -> Option<ThemeFontWord> {
        let (major, script) = match family.strip_prefix("+mj-") {
            Some(script) => (true, script),
            None => (false, family.strip_prefix("+mn-")?),
        };
        Some(match (major, script) {
            (true, s) if s == own => ThemeFontWord::Major,
            (false, s) if s == own => ThemeFontWord::Minor,
            (true, "lt") => ThemeFontWord::MajorLatin,
            (false, "lt") => ThemeFontWord::MinorLatin,
            (true, "ea") => ThemeFontWord::MajorEastAsian,
            (false, "ea") => ThemeFontWord::MinorEastAsian,
            (true, "cs") => ThemeFontWord::MajorComplexScript,
            (false, "cs") => ThemeFontWord::MinorComplexScript,
            _ => return None,
        })
    }

    /// [`Self::of_code`] read back; refused when it names the member's own script by script.
    pub fn code(self, own: &str, member: &str) -> Result<String, String> {
        let (collection, script) = match self {
            ThemeFontWord::Major => ("mj", own),
            ThemeFontWord::Minor => ("mn", own),
            ThemeFontWord::MajorLatin => ("mj", "lt"),
            ThemeFontWord::MinorLatin => ("mn", "lt"),
            ThemeFontWord::MajorEastAsian => ("mj", "ea"),
            ThemeFontWord::MinorEastAsian => ("mn", "ea"),
            ThemeFontWord::MajorComplexScript => ("mj", "cs"),
            ThemeFontWord::MinorComplexScript => ("mn", "cs"),
        };
        if !matches!(self, ThemeFontWord::Major | ThemeFontWord::Minor) && script == own {
            let plain = if collection == "mj" { "major" } else { "minor" };
            let named = match script {
                "lt" => "Latin",
                "ea" => "EastAsian",
                _ => "ComplexScript",
            };
            return Err(format!("`{member}` is `{plain}`, not `{plain}{named}`: a script's word names another script's theme font"));
        }
        Ok(format!("+{collection}-{script}"))
    }
}

/// A font family as stored: a theme font (`+mj-lt`, `+mn-ea`, `own` the member's script part) as
/// `themeFont…`, any other as `fontFamily…`.
pub fn split_theme_font(family: Option<String>, own: &str) -> (Option<String>, Option<ThemeFontWord>) {
    match family.as_deref().and_then(|f| ThemeFontWord::of_code(f, own)) {
        Some(word) => (None, Some(word)),
        None => (family, None),
    }
}

/// [`split_theme_font`] read back: a font family or a theme font, not both, and a font family is
/// never a theme font's code.
pub fn join_theme_font(family: Option<String>, theme: Option<ThemeFontWord>, own: &str, member: &str) -> Result<Option<String>, String> {
    let theme_member = format!("themeFont{}", member.trim_start_matches("fontFamily"));
    match (family, theme) {
        (Some(_), Some(_)) => Err(format!("give `{member}` for a font family or `{theme_member}` for a theme font, not both")),
        (Some(f), None) if f.starts_with("+mj-") || f.starts_with("+mn-") => {
            Err(format!("a theme font is `{theme_member}` (`major`, `minor`, or another script's as `minorEastAsian`…), not the font family `{f}`"))
        }
        (family, None) => Ok(family),
        (None, Some(word)) => word.code(own, &theme_member).map(Some),
    }
}

impl From<RunProps> for RunPropsRepr {
    fn from(p: RunProps) -> RunPropsRepr {
        let (color, fill) = split_paint(p.fill);
        let (font_family, theme_font) = split_theme_font(p.font_family, "lt");
        let (font_family_east_asian, theme_font_east_asian) = split_theme_font(p.font_family_east_asian, "ea");
        let (font_family_complex_script, theme_font_complex_script) = split_theme_font(p.font_family_complex_script, "cs");
        RunPropsRepr {
            font_family,
            font_family_east_asian,
            font_family_complex_script,
            theme_font,
            theme_font_east_asian,
            theme_font_complex_script,
            font_family_symbol: p.font_family_symbol,
            font_size: p.font_size,
            bold: p.bold,
            italic: p.italic,
            underline: p.underline,
            underline_color: p.underline_color,
            strikethrough: p.strikethrough,
            baseline: p.baseline,
            caps: p.caps,
            spacing: p.spacing,
            kerning_from: p.kern,
            color,
            fill,
            stroke: p.stroke,
            highlight: p.highlight,
            link: p.link,
            language: p.lang,
            effects: p.effects,
            proofing: p.no_proof.map(|no| !no),
        }
    }
}

impl TryFrom<RunPropsRepr> for RunProps {
    type Error = String;
    fn try_from(r: RunPropsRepr) -> Result<RunProps, String> {
        Ok(RunProps {
            font_family: join_theme_font(r.font_family, r.theme_font, "lt", "fontFamily")?,
            font_family_east_asian: join_theme_font(r.font_family_east_asian, r.theme_font_east_asian, "ea", "fontFamilyEastAsian")?,
            font_family_complex_script: join_theme_font(r.font_family_complex_script, r.theme_font_complex_script, "cs", "fontFamilyComplexScript")?,
            font_family_symbol: r.font_family_symbol,
            font_size: r.font_size,
            bold: r.bold,
            italic: r.italic,
            underline: r.underline,
            underline_color: r.underline_color,
            strikethrough: r.strikethrough,
            baseline: r.baseline,
            caps: r.caps,
            spacing: r.spacing,
            kern: r.kerning_from,
            fill: join_paint(r.color, r.fill)?,
            stroke: r.stroke,
            highlight: r.highlight,
            link: r.link,
            lang: r.language,
            effects: r.effects,
            no_proof: r.proofing.map(|proofing| !proofing),
        })
    }
}

impl RunProps {
    pub fn is_empty(&self) -> bool {
        *self == RunProps::default()
    }

    /// Fills the members not set from `parent`. Effects inherit as one set.
    pub fn inherit(&mut self, parent: &RunProps) {
        macro_rules! take {
            ($($f:ident),*) => { $( if self.$f.is_none() { self.$f.clone_from(&parent.$f); } )* };
        }
        take!(
            font_family,
            font_family_east_asian,
            font_family_complex_script,
            font_family_symbol,
            font_size,
            bold,
            italic,
            underline,
            underline_color,
            strikethrough,
            baseline,
            caps,
            spacing,
            kern,
            fill,
            stroke,
            highlight,
            link,
            lang,
            effects,
            no_proof
        );
    }

    /// The properties as KDM marks: each member written is one mark, under its name, with its
    /// value as written here ([`RUN_MARKS`]).
    pub fn to_marks(&self) -> BTreeMap<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map.into_iter().collect(),
            _ => BTreeMap::new(),
        }
    }

    /// The properties from a run's marks. Marks that are not run properties (a kit's own, such
    /// as an anchor) are ignored; a run property's mark whose value does not read fails, naming
    /// it.
    pub fn from_marks<'a>(marks: impl IntoIterator<Item = (&'a str, &'a Value)>) -> Result<RunProps, ConvertError> {
        let map: serde_json::Map<String, Value> =
            marks.into_iter().filter(|(k, _)| run_mark(k).is_some()).map(|(k, v)| (k.to_string(), v.clone())).collect();
        match serde_json::from_value::<RunProps>(Value::Object(map.clone())) {
            Ok(props) => Ok(props),
            Err(error) => {
                for (key, value) in &map {
                    let one: serde_json::Map<String, Value> = std::iter::once((key.clone(), value.clone())).collect();
                    if let Err(e) = serde_json::from_value::<RunProps>(Value::Object(one)) {
                        return Err(ConvertError(format!("text mark `{key}`: {e}")));
                    }
                }
                Err(ConvertError(format!("text marks: {error}")))
            }
        }
    }
}

/// What a run is. A text run is left out of the JSON; the others are `kind`.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum RunKind {
    #[default]
    Text,
    /// A line break inside the paragraph (`a:br`); its `text` is empty.
    Break,
    /// A field (`a:fld`) of a type in words (`slideNumber`, `dateTime`…); its `text` is its last
    /// value. A `dateTime` field's `format` is a Unicode date pattern (`"MMMM d, yyyy"`); left out,
    /// the short date of the run's language. DrawingML's codes (`slidenum`, `datetime1`…
    /// `datetime13`) are not field types here: [`crate::drawingml::field_from_ooxml`] and
    /// [`crate::drawingml::field_ooxml`] convert at that boundary.
    Field { field: String, format: Option<String> },
    /// An inline equation; its `text` is the equation's linear form.
    Math(Box<Math>),
}

/// A run: its characters, what it is, and its properties (written as its own members, as
/// `KitDrawing` writes a run's `size` and `bold`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RunRepr", into = "RunRepr")]
pub struct Run {
    pub text: String,
    pub kind: RunKind,
    pub props: RunProps,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum RunKindWord {
    Text,
    Break,
    Field,
    Math,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunRepr {
    #[serde(default)]
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<RunKindWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    math: Option<Box<Math>>,
    #[serde(flatten)]
    props: RunProps,
}

impl From<Run> for RunRepr {
    fn from(r: Run) -> RunRepr {
        let (kind, field, format, math) = match r.kind {
            RunKind::Text => (None, None, None, None),
            RunKind::Break => (Some(RunKindWord::Break), None, None, None),
            RunKind::Field { field, format } => (Some(RunKindWord::Field), Some(field), format, None),
            RunKind::Math(m) => (Some(RunKindWord::Math), None, None, Some(m)),
        };
        RunRepr { text: r.text, kind, field, format, math, props: r.props }
    }
}

impl TryFrom<RunRepr> for Run {
    type Error = String;
    fn try_from(r: RunRepr) -> Result<Run, String> {
        let kind = match (r.kind.unwrap_or(RunKindWord::Text), r.field, r.format, r.math) {
            (RunKindWord::Text, None, None, None) => RunKind::Text,
            (RunKindWord::Break, None, None, None) => RunKind::Break,
            (RunKindWord::Field, Some(field), format, None) => {
                if crate::drawingml::is_date_field_code(&field) {
                    return Err(format!(
                        "a run's `field` `{field}` is a file format's code: the slide number is {{\"field\": \"slideNumber\"}} and a date field {{\"field\": \"dateTime\", \"format\": \"<Unicode date pattern, such as MMMM d, yyyy>\"}} (`format` left out: the language's short date)"
                    ));
                }
                match &format {
                    Some(_) if field != "dateTime" => {
                        return Err(format!("a run's `format` goes with `\"field\": \"dateTime\"`, not `{field}`"));
                    }
                    Some(pattern) if pattern.trim().is_empty() => {
                        return Err("a date field's `format` is a Unicode date pattern (`M/d/yyyy`, `MMMM d, yyyy`), not empty; leave it out for the language's short date".into());
                    }
                    _ => {}
                }
                RunKind::Field { field, format }
            }
            (RunKindWord::Math, None, None, Some(math)) => RunKind::Math(math),
            _ => {
                return Err(
                    "a run's `field` (and a date field's `format`) go with `\"kind\": \"field\"` and its `math` with `\"kind\": \"math\"`".into()
                );
            }
        };
        Ok(Run { text: r.text, kind, props: r.props })
    }
}

impl Run {
    /// A text run without properties.
    pub fn new(text: &str) -> Run {
        Run { text: text.into(), ..Default::default() }
    }
    /// A text run with `props`.
    pub fn with(text: &str, props: RunProps) -> Run {
        Run { text: text.into(), kind: RunKind::Text, props }
    }
    /// A line break.
    pub fn line_break() -> Run {
        Run { kind: RunKind::Break, ..Default::default() }
    }
    /// The characters the run adds to its paragraph (a break is `U+000B`).
    pub fn content(&self) -> &str {
        match self.kind {
            RunKind::Break => "\u{b}",
            _ => &self.text,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// List styles

/// One level's paragraph and run defaults, written `paragraph` and `marks` (the word for run
/// properties, as a kit's text marks are).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct LevelStyle {
    #[serde(rename = "paragraph", skip_serializing_if = "ParaProps::is_empty")]
    pub para: ParaProps,
    #[serde(rename = "marks", skip_serializing_if = "RunProps::is_empty")]
    pub run: RunProps,
}

impl LevelStyle {
    /// Fills the members not set from `parent`.
    pub fn inherit(&mut self, parent: &LevelStyle) {
        self.para.inherit(&parent.para);
        self.run.inherit(&parent.run);
    }
}

/// Paragraph and run defaults by outline level (`a:lstStyle`, a master's text styles). Written
/// as `levels`, an object of the levels set by their number (`{"1": {…}, "3": {…}}`), and
/// `defaultLevel` (`a:defPPr`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ListStyle {
    /// Levels 1 to 9 at index 0 to 8; `None`: not set.
    #[serde(with = "levels", skip_serializing_if = "levels::is_empty")]
    pub levels: Vec<Option<LevelStyle>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_level: Option<Box<LevelStyle>>,
}

impl ListStyle {
    pub fn is_empty(&self) -> bool {
        self.levels.iter().all(Option::is_none) && self.default_level.is_none()
    }
    /// Level `level` (0 to 8).
    pub fn level(&self, level: u8) -> Option<&LevelStyle> {
        self.levels.get(usize::from(level)).and_then(Option::as_ref)
    }
    /// Sets level `level` (0 to 8; higher is 8).
    pub fn set(&mut self, level: u8, style: LevelStyle) {
        let i = usize::from(level).min(8);
        if self.levels.len() <= i {
            self.levels.resize(i + 1, None);
        }
        if let Some(slot) = self.levels.get_mut(i) {
            *slot = Some(style);
        }
    }
    /// Fills each level from `parent`'s.
    pub fn inherit(&mut self, parent: &ListStyle) {
        for (i, p) in parent.levels.iter().enumerate() {
            let Some(p) = p else { continue };
            if self.levels.len() <= i {
                self.levels.resize(i + 1, None);
            }
            if let Some(slot) = self.levels.get_mut(i) {
                match slot {
                    Some(own) => own.inherit(p),
                    None => *slot = Some(p.clone()),
                }
            }
        }
        match (&mut self.default_level, &parent.default_level) {
            (Some(own), Some(p)) => own.inherit(p),
            (own @ None, Some(p)) => *own = Some(p.clone()),
            _ => {}
        }
    }
}

mod levels {
    use std::collections::BTreeMap;

    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::LevelStyle;

    pub fn is_empty(levels: &[Option<LevelStyle>]) -> bool {
        levels.iter().all(Option::is_none)
    }

    pub fn serialize<S: Serializer>(levels: &[Option<LevelStyle>], s: S) -> Result<S::Ok, S::Error> {
        let by_number: BTreeMap<String, &LevelStyle> =
            levels.iter().enumerate().filter_map(|(i, l)| l.as_ref().map(|l| ((i + 1).to_string(), l))).collect();
        by_number.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Option<LevelStyle>>, D::Error> {
        let by_number = BTreeMap::<String, LevelStyle>::deserialize(d)?;
        let mut out: Vec<Option<LevelStyle>> = Vec::new();
        for (key, style) in by_number {
            let Some(index) = key.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|i| *i < 9) else {
                return Err(D::Error::custom(format!("a list style's level is \"1\" to \"9\", not \"{key}\"")));
            };
            if out.len() <= index {
                out.resize(index + 1, None);
            }
            if let Some(slot) = out.get_mut(index) {
                *slot = Some(style);
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------
// Marks

/// How a mark grows when text is typed at a marked range's end (`KitModel` M4c).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Expand {
    After,
    Before,
    Both,
    None,
}

impl Expand {
    pub fn name(self) -> &'static str {
        match self {
            Expand::After => "after",
            Expand::Before => "before",
            Expand::Both => "both",
            Expand::None => "none",
        }
    }
}

/// The value a run mark holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkValue {
    /// `true` or `false`.
    Bool,
    /// A number in a unit of `KitModel` M29 (`pt`, `ratio`).
    Number(&'static str),
    /// A string (a typeface, a language tag).
    Text,
    /// One of these words.
    Words(&'static [&'static str]),
    /// A shared type's JSON (`kdm.Color`).
    Type(&'static str),
}

/// A run property as a mark: its name (the member's name in [`RunProps`]' JSON), its value and
/// how it grows. `shared` marks the ones doc, sheet and slide all declare for their text (doc's
/// and sheet's body text has no stroke, effects or symbol font).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunMark {
    pub name: &'static str,
    pub value: MarkValue,
    pub expand: Expand,
    pub shared: bool,
}

const fn mark(name: &'static str, value: MarkValue, shared: bool) -> RunMark {
    RunMark { name, value, expand: Expand::After, shared }
}

/// Every run property, as the mark a kit stores it as, in [`RunProps`]' JSON order. A link does
/// not grow (`none`); every other mark grows after (text typed at its end takes it).
pub const RUN_MARKS: &[RunMark] = &[
    mark("fontFamily", MarkValue::Text, true),
    mark("fontFamilyEastAsian", MarkValue::Text, true),
    mark("fontFamilyComplexScript", MarkValue::Text, true),
    mark("themeFont", MarkValue::Words(&THEME_FONT_WORDS), true),
    mark("themeFontEastAsian", MarkValue::Words(&THEME_FONT_EAST_ASIAN_WORDS), true),
    mark("themeFontComplexScript", MarkValue::Words(&THEME_FONT_COMPLEX_SCRIPT_WORDS), true),
    mark("fontFamilySymbol", MarkValue::Text, false),
    mark("fontSize", MarkValue::Number("pt"), true),
    mark("bold", MarkValue::Bool, true),
    mark("italic", MarkValue::Bool, true),
    mark("underline", MarkValue::Words(&Underline::WORDS), true),
    mark("underlineColor", MarkValue::Type("kdm.Color"), false),
    mark("strikethrough", MarkValue::Words(&["none", "single", "double"]), true),
    mark("baseline", MarkValue::Number("ratio"), true),
    mark("caps", MarkValue::Words(&["none", "small", "all"]), false),
    mark("spacing", MarkValue::Number("pt"), false),
    mark("kerningFrom", MarkValue::Number("pt"), false),
    mark("color", MarkValue::Type("kdm.Color"), true),
    mark("fill", MarkValue::Type("office.Fill"), false),
    mark("stroke", MarkValue::Type("office.Stroke"), false),
    mark("highlight", MarkValue::Type("kdm.Color"), true),
    RunMark { name: "link", value: MarkValue::Type("office.Hyperlink"), expand: Expand::None, shared: true },
    mark("language", MarkValue::Text, true),
    mark("effects", MarkValue::Type("office.Effects"), false),
    mark("proofing", MarkValue::Bool, false),
];

/// The run mark named `name`.
pub fn run_mark(name: &str) -> Option<&'static RunMark> {
    RUN_MARKS.iter().find(|m| m.name == name)
}

impl RunMark {
    /// Its definition in a KDM schema's `marks` (`KitModel` M4c, M31): `expand`, and `type` for
    /// a mark whose value is a shared type, `unit` for a number (`{"expand":"after","unit":"pt"}`)
    /// and `values` for a word.
    pub fn definition(&self) -> Value {
        let mut def = serde_json::Map::new();
        def.insert("expand".into(), Value::from(self.expand.name()));
        match self.value {
            MarkValue::Type(name) => {
                def.insert("type".into(), Value::from(name));
            }
            MarkValue::Number(unit) => {
                def.insert("unit".into(), Value::from(unit));
            }
            MarkValue::Words(words) => {
                def.insert("values".into(), Value::from(words.to_vec()));
            }
            MarkValue::Bool | MarkValue::Text => {}
        }
        Value::Object(def)
    }

    /// [`RunMark::definition`] with the `kind` of a boolean or string mark (`KitModel` M31), so
    /// every run mark is described: `{"expand":"after","kind":"boolean"}` for `bold`.
    pub fn complete_definition(&self) -> Value {
        let mut def = self.definition();
        let kind = match self.value {
            MarkValue::Bool => Some("boolean"),
            MarkValue::Text => Some("string"),
            _ => None,
        };
        if let (Some(kind), Some(map)) = (kind, def.as_object_mut()) {
            map.insert("kind".into(), Value::from(kind));
        }
        def
    }
}

// ---------------------------------------------------------------------------------------------
// The description

/// A described text body, stored: every frame member set to the value described.
impl TryFrom<&crate::model::TextBody> for TextBody {
    type Error = ConvertError;
    fn try_from(b: &crate::model::TextBody) -> Result<TextBody, ConvertError> {
        use crate::model;
        let mut paragraphs = Vec::with_capacity(b.paragraphs.len());
        for p in &b.paragraphs {
            let mut runs = Vec::with_capacity(p.runs.len());
            for r in &p.runs {
                let props = RunProps {
                    font_family: join_theme_font(r.font_family.clone(), r.theme_font, "lt", "fontFamily").map_err(ConvertError)?,
                    font_family_east_asian: join_theme_font(r.font_family_east_asian.clone(), r.theme_font_east_asian, "ea", "fontFamilyEastAsian")
                        .map_err(ConvertError)?,
                    font_family_complex_script: join_theme_font(
                        r.font_family_complex_script.clone(),
                        r.theme_font_complex_script,
                        "cs",
                        "fontFamilyComplexScript",
                    )
                    .map_err(ConvertError)?,
                    font_size: r.font_size,
                    bold: r.bold,
                    italic: r.italic,
                    underline: r.underline,
                    fill: r.color.as_ref().map(|c| super::convert::stored_colour(c).map(Fill::Solid)).transpose()?,
                    strikethrough: r.strikethrough,
                    baseline: r.baseline,
                    highlight: r.highlight.as_ref().map(super::convert::stored_colour).transpose()?,
                    caps: r.caps,
                    spacing: r.spacing,
                    stroke: r.stroke.clone(),
                    effects: r.effects.clone(),
                    link: r.link.clone(),
                    ..Default::default()
                };
                runs.push(Run::with(&r.text, props));
            }
            let level = p.level.unwrap_or_default();
            if level > 8 {
                return Err(ConvertError(format!("a paragraph's level is 0 to 8, not {level}")));
            }
            paragraphs.push(Paragraph {
                props: ParaProps {
                    align: p.align,
                    align_last: p.align_last,
                    justify_by: p.justify_by,
                    margin_left: p.indent_left,
                    margin_right: p.indent_right,
                    indent: p.indent_first_line,
                    line_spacing: p.line_spacing,
                    space_before: p.space_before,
                    space_after: p.space_after,
                    bullet: p.bullet.clone(),
                    bullet_color: p.bullet_color.as_ref().map(super::convert::stored_colour).transpose()?,
                    bullet_size: p.bullet_size,
                    rtl: p.right_to_left,
                    ..Default::default()
                },
                level,
                runs,
                ..Default::default()
            });
        }
        Ok(TextBody {
            paragraphs,
            vertical_align: Some(match b.vertical_align {
                model::VerticalAlign::Top => VerticalAlign::Top,
                model::VerticalAlign::Center => VerticalAlign::Center,
                model::VerticalAlign::Bottom => VerticalAlign::Bottom,
            }),
            insets: b.insets.map(Some),
            wrap: Some(b.wrap),
            autofit: Some(b.autofit),
            warp: b.warp.clone(),
            direction: b.text_direction,
            columns: b.columns,
            column_spacing: b.column_spacing,
            ..Default::default()
        })
    }
}

/// The stored text body, described: a frame member not set takes DrawingML's default (top,
/// 0.1 inch and 0.05 inch insets, wrapped, no autofit); a justified or distributed vertical
/// alignment is described as `top`; a paragraph gives its `align`, `alignLast`, `justifyBy`,
/// indents, spacing, bullet and level as stored; a run gives its text (a break as `U+000B`), its
/// Latin, East Asian and complex script font families or theme fonts, font size, bold,
/// italic, underline, its colour when its paint is one colour that is not the automatic one,
/// strikethrough, baseline, highlight, capitals, character spacing, outline, effects and link; the
/// body its text direction and columns. The other members are left out.
impl TryFrom<&TextBody> for crate::model::TextBody {
    type Error = ConvertError;
    fn try_from(b: &TextBody) -> Result<crate::model::TextBody, ConvertError> {
        use crate::model;
        let mut paragraphs = Vec::with_capacity(b.paragraphs.len());
        for p in &b.paragraphs {
            let mut runs = Vec::with_capacity(p.runs.len());
            for r in &p.runs {
                let color = match &r.props.fill {
                    Some(Fill::Solid(c)) if !c.is_auto() => Some(super::convert::described_colour(c)?),
                    _ => None,
                };
                let (font_family, theme_font) = split_theme_font(r.props.font_family.clone(), "lt");
                let (font_family_east_asian, theme_font_east_asian) = split_theme_font(r.props.font_family_east_asian.clone(), "ea");
                let (font_family_complex_script, theme_font_complex_script) = split_theme_font(r.props.font_family_complex_script.clone(), "cs");
                runs.push(model::Run {
                    text: r.content().to_string(),
                    font_family,
                    font_family_east_asian,
                    font_family_complex_script,
                    theme_font,
                    theme_font_east_asian,
                    theme_font_complex_script,
                    font_size: r.props.font_size,
                    bold: r.props.bold,
                    italic: r.props.italic,
                    underline: r.props.underline,
                    color,
                    strikethrough: r.props.strikethrough,
                    baseline: r.props.baseline,
                    highlight: r.props.highlight.as_ref().map(super::convert::described_colour).transpose()?,
                    caps: r.props.caps,
                    spacing: r.props.spacing,
                    stroke: r.props.stroke.clone(),
                    effects: r.props.effects.clone(),
                    link: r.props.link.clone(),
                });
            }
            paragraphs.push(model::Paragraph {
                align: p.props.align,
                align_last: p.props.align_last,
                justify_by: p.props.justify_by,
                indent_left: p.props.margin_left,
                indent_right: p.props.margin_right,
                indent_first_line: p.props.indent,
                line_spacing: p.props.line_spacing,
                space_before: p.props.space_before,
                space_after: p.props.space_after,
                bullet: p.props.bullet.clone(),
                bullet_color: p.props.bullet_color.as_ref().map(super::convert::described_colour).transpose()?,
                bullet_size: p.props.bullet_size,
                right_to_left: p.props.rtl,
                level: (p.level > 0).then_some(p.level),
                runs,
            });
        }
        Ok(model::TextBody {
            paragraphs,
            vertical_align: match b.vertical_align {
                Some(VerticalAlign::Center) => model::VerticalAlign::Center,
                Some(VerticalAlign::Bottom) => model::VerticalAlign::Bottom,
                _ => model::VerticalAlign::Top,
            },
            insets: b.resolved_insets(),
            wrap: b.wrap.unwrap_or(true),
            autofit: b.autofit.unwrap_or_default(),
            warp: b.warp.clone(),
            text_direction: b.direction.filter(|direction| *direction != TextDirection::Horizontal),
            columns: b.columns.filter(|columns| *columns > 1),
            column_spacing: b.column_spacing,
        })
    }
}
