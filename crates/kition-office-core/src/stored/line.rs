// Copied from kition-sdk crates/kition-office-core/src/stored/line.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! T3: a line (an outline, a connector, a border drawn with a pen), in the form `KitDrawing`
//! (DR7) describes a stroke, with the pen's other members added.

use serde::{Deserialize, Serialize};

use super::fill::Fill;
use kition_kdm::color::Color;

/// A pen. Every member is optional: one left out is inherited (from the theme style, the
/// placeholder, the default line).
///
/// Written as `KitDrawing` writes a stroke: `{"none":true}` for no line, `color` for a solid
/// one, then `width` and `dash`. A line painted otherwise (a gradient, a pattern) has its paint in
/// `fill`, which never holds `none` or a solid colour.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "LineRepr", into = "LineRepr")]
pub struct Line {
    /// What the line is painted with; [`Fill::None`] hides it.
    pub fill: Option<Fill>,
    /// Width, points.
    pub width: Option<f64>,
    pub dash: Option<Dash>,
    pub cap: Option<LineCap>,
    pub join: Option<LineJoin>,
    pub compound: Option<Compound>,
    /// The arrowhead at the line's start.
    pub head: Option<LineEnd>,
    /// The arrowhead at the line's end.
    pub tail: Option<LineEnd>,
    /// Where the pen runs: centred on the path or inside it.
    pub pen_align: Option<PenAlign>,
    /// The miter limit of a [`LineJoin::Miter`] join, as a multiple of the width (8 is 800%).
    pub miter_limit: Option<f64>,
}

/// [`Line`] as written.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LineRepr {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    none: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fill: Option<Fill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dash: Option<Dash>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cap: Option<LineCap>,
    #[serde(skip_serializing_if = "Option::is_none")]
    join: Option<LineJoin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compound: Option<Compound>,
    #[serde(skip_serializing_if = "Option::is_none")]
    head: Option<LineEnd>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tail: Option<LineEnd>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pen_align: Option<PenAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    miter_limit: Option<f64>,
}

impl From<Line> for LineRepr {
    fn from(l: Line) -> LineRepr {
        let (none, color, fill) = match l.fill {
            None => (false, None, None),
            Some(Fill::None) => (true, None, None),
            Some(Fill::Solid(c)) => (false, Some(c), None),
            Some(other) => (false, None, Some(other)),
        };
        LineRepr {
            none,
            color,
            fill,
            width: l.width,
            dash: l.dash,
            cap: l.cap,
            join: l.join,
            compound: l.compound,
            head: l.head,
            tail: l.tail,
            pen_align: l.pen_align,
            miter_limit: l.miter_limit,
        }
    }
}

impl TryFrom<LineRepr> for Line {
    type Error = String;
    fn try_from(r: LineRepr) -> Result<Line, String> {
        let fill = match (r.none, r.color, r.fill) {
            (false, None, None) => None,
            (true, None, None) => Some(Fill::None),
            (false, Some(c), None) => Some(Fill::Solid(c)),
            (false, None, Some(Fill::None | Fill::Solid(_))) => {
                return Err("a line with no paint is `\"none\": true`, a solid one has `color`, not `fill`".into());
            }
            (false, None, Some(other)) => Some(other),
            _ => return Err("a line has at most one of `none`, `color` and `fill`".into()),
        };
        Ok(Line {
            fill,
            width: r.width,
            dash: r.dash,
            cap: r.cap,
            join: r.join,
            compound: r.compound,
            head: r.head,
            tail: r.tail,
            pen_align: r.pen_align,
            miter_limit: r.miter_limit,
        })
    }
}

impl Line {
    /// A solid line in `color`, `width` points wide.
    pub fn solid(color: Color, width: f64) -> Line {
        Line { fill: Some(Fill::Solid(color)), width: Some(width), ..Default::default() }
    }
    /// No line.
    pub fn none() -> Line {
        Line { fill: Some(Fill::None), ..Default::default() }
    }
    /// Whether nothing is set.
    pub fn is_empty(&self) -> bool {
        *self == Line::default()
    }
    /// Fills the members not set from `parent`.
    pub fn inherit(&mut self, parent: &Line) {
        if self.fill.is_none() {
            self.fill.clone_from(&parent.fill);
        }
        self.width = self.width.or(parent.width);
        if self.dash.is_none() {
            self.dash.clone_from(&parent.dash);
        }
        self.cap = self.cap.or(parent.cap);
        self.join = self.join.or(parent.join);
        self.compound = self.compound.or(parent.compound);
        self.head = self.head.or(parent.head);
        self.tail = self.tail.or(parent.tail);
        self.pen_align = self.pen_align.or(parent.pen_align);
        self.miter_limit = self.miter_limit.or(parent.miter_limit);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineCap {
    #[default]
    Flat,
    Round,
    Square,
}

impl LineCap {
    pub const ALL: [LineCap; 3] = [LineCap::Flat, LineCap::Round, LineCap::Square];

    /// Its DrawingML name (`ST_LineCap`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            LineCap::Flat => "flat",
            LineCap::Round => "rnd",
            LineCap::Square => "sq",
        }
    }

    /// The cap a DrawingML `cap` names.
    pub fn from_ooxml(name: &str) -> Option<LineCap> {
        LineCap::ALL.into_iter().find(|c| c.ooxml() == name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineJoin {
    #[default]
    Round,
    Bevel,
    Miter,
}

/// Single, double or triple lines (DrawingML `ST_CompoundLine`, whose words these are except
/// `sng`, `dbl` and `tri`: [`Compound::ooxml`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Compound {
    #[default]
    Single,
    Double,
    ThickThin,
    ThinThick,
    Triple,
}

impl Compound {
    pub const ALL: [Compound; 5] = [Compound::Single, Compound::Double, Compound::ThickThin, Compound::ThinThick, Compound::Triple];

    /// Its DrawingML name (`ST_CompoundLine`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            Compound::Single => "sng",
            Compound::Double => "dbl",
            Compound::ThickThin => "thickThin",
            Compound::ThinThick => "thinThick",
            Compound::Triple => "tri",
        }
    }

    /// The compound line a DrawingML `cmpd` names.
    pub fn from_ooxml(name: &str) -> Option<Compound> {
        Compound::ALL.into_iter().find(|c| c.ooxml() == name)
    }
}

/// Where the pen runs: centred on the path, or inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PenAlign {
    #[default]
    Center,
    Inside,
}

impl PenAlign {
    pub const ALL: [PenAlign; 2] = [PenAlign::Center, PenAlign::Inside];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            PenAlign::Center => "center",
            PenAlign::Inside => "inside",
        }
    }

    /// Its DrawingML name (`ST_PenAlignment`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            PenAlign::Center => "ctr",
            PenAlign::Inside => "in",
        }
    }

    /// The alignment a DrawingML `algn` names.
    pub fn from_ooxml(name: &str) -> Option<PenAlign> {
        PenAlign::ALL.into_iter().find(|p| p.ooxml() == name)
    }
}

/// A dash: a preset's name (`"shortDot"`, as `KitDrawing` writes it) or custom dash and space
/// lengths in multiples of the line's width, `[dash, space]` in memory and written by name
/// (`[{"dash":4.0,"space":3.0},{"dash":1.0,"space":3.0}]`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Dash {
    Preset(DashPreset),
    Custom(#[serde(with = "dash_segments")] Vec<[f64; 2]>),
}

/// Custom dash segments by name, `{dash, space}`, never pairs.
mod dash_segments {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::{Map, Value};

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Segment {
        dash: f64,
        space: f64,
    }

    pub fn serialize<S: Serializer>(segments: &[[f64; 2]], s: S) -> Result<S::Ok, S::Error> {
        segments.iter().map(|[dash, space]| Segment { dash: *dash, space: *space }).collect::<Vec<_>>().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<[f64; 2]>, D::Error> {
        let maps =
            Vec::<Map<String, Value>>::deserialize(d).map_err(|_| D::Error::custom("a custom dash is [{dash, space}, ...] by name, not pairs"))?;
        maps.into_iter()
            .map(|map| serde_json::from_value::<Segment>(Value::Object(map)).map(|s| [s.dash, s.space]).map_err(D::Error::custom))
            .collect()
    }
}

impl Dash {
    /// Dash and gap lengths in multiples of the line's width (empty: solid).
    pub fn pattern(&self) -> Vec<f64> {
        match self {
            Dash::Custom(pattern) => pattern.iter().flat_map(|p| [p[0], p[1]]).collect(),
            Dash::Preset(name) => name.pattern().to_vec(),
        }
    }
}

/// The preset dashes. The `long` ones have long dashes; the `short` ones are the system dashes,
/// drawn with short dashes and gaps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DashPreset {
    #[default]
    Solid,
    Dot,
    Dash,
    LongDash,
    DashDot,
    LongDashDot,
    LongDashDotDot,
    ShortDash,
    ShortDot,
    ShortDashDot,
    ShortDashDotDot,
}

impl DashPreset {
    pub const ALL: [DashPreset; 11] = [
        DashPreset::Solid,
        DashPreset::Dot,
        DashPreset::Dash,
        DashPreset::LongDash,
        DashPreset::DashDot,
        DashPreset::LongDashDot,
        DashPreset::LongDashDotDot,
        DashPreset::ShortDash,
        DashPreset::ShortDot,
        DashPreset::ShortDashDot,
        DashPreset::ShortDashDotDot,
    ];

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            DashPreset::Solid => "solid",
            DashPreset::Dot => "dot",
            DashPreset::Dash => "dash",
            DashPreset::LongDash => "longDash",
            DashPreset::DashDot => "dashDot",
            DashPreset::LongDashDot => "longDashDot",
            DashPreset::LongDashDotDot => "longDashDotDot",
            DashPreset::ShortDash => "shortDash",
            DashPreset::ShortDot => "shortDot",
            DashPreset::ShortDashDot => "shortDashDot",
            DashPreset::ShortDashDotDot => "shortDashDotDot",
        }
    }

    pub fn parse(name: &str) -> Option<DashPreset> {
        DashPreset::ALL.into_iter().find(|d| d.name() == name)
    }

    /// Its DrawingML name (`ST_PresetLineDashVal`), for the readers and writers of Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            DashPreset::Solid => "solid",
            DashPreset::Dot => "dot",
            DashPreset::Dash => "dash",
            DashPreset::LongDash => "lgDash",
            DashPreset::DashDot => "dashDot",
            DashPreset::LongDashDot => "lgDashDot",
            DashPreset::LongDashDotDot => "lgDashDotDot",
            DashPreset::ShortDash => "sysDash",
            DashPreset::ShortDot => "sysDot",
            DashPreset::ShortDashDot => "sysDashDot",
            DashPreset::ShortDashDotDot => "sysDashDotDot",
        }
    }

    /// The preset a DrawingML `prstDash` names.
    pub fn from_ooxml(name: &str) -> Option<DashPreset> {
        DashPreset::ALL.into_iter().find(|d| d.ooxml() == name)
    }

    /// Dash and gap lengths in multiples of the line's width, as the preset's definition draws
    /// them (empty: solid).
    pub fn pattern(self) -> &'static [f64] {
        match self {
            DashPreset::Solid => &[],
            DashPreset::Dot => &[1.0, 3.0],
            DashPreset::Dash => &[4.0, 3.0],
            DashPreset::LongDash => &[8.0, 3.0],
            DashPreset::DashDot => &[4.0, 3.0, 1.0, 3.0],
            DashPreset::LongDashDot => &[8.0, 3.0, 1.0, 3.0],
            DashPreset::LongDashDotDot => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
            DashPreset::ShortDash => &[3.0, 1.0],
            DashPreset::ShortDot => &[1.0, 1.0],
            DashPreset::ShortDashDot => &[3.0, 1.0, 1.0, 1.0],
            DashPreset::ShortDashDotDot => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        }
    }
}

/// An arrowhead: its kind, width and length (each `small`, `medium` or `large`; `medium` is left
/// out).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineEnd {
    pub kind: LineEndKind,
    #[serde(default, skip_serializing_if = "LineEndSize::is_medium")]
    pub width: LineEndSize,
    #[serde(default, skip_serializing_if = "LineEndSize::is_medium")]
    pub length: LineEndSize,
}

/// The DrawingML arrowheads (`ST_LineEndType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineEndKind {
    #[default]
    None,
    Triangle,
    Stealth,
    Diamond,
    Oval,
    Arrow,
}

/// An arrowhead's width or length relative to the line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineEndSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl LineEndSize {
    pub const ALL: [LineEndSize; 3] = [LineEndSize::Small, LineEndSize::Medium, LineEndSize::Large];

    fn is_medium(&self) -> bool {
        *self == LineEndSize::Medium
    }

    /// Its name, as stored.
    pub fn name(self) -> &'static str {
        match self {
            LineEndSize::Small => "small",
            LineEndSize::Medium => "medium",
            LineEndSize::Large => "large",
        }
    }

    /// Its DrawingML name (`ST_LineEndWidth`, `ST_LineEndLength`), for the readers and writers of
    /// Office files.
    pub fn ooxml(self) -> &'static str {
        match self {
            LineEndSize::Small => "sm",
            LineEndSize::Medium => "med",
            LineEndSize::Large => "lg",
        }
    }

    /// The size a DrawingML `w` or `len` names.
    pub fn from_ooxml(name: &str) -> Option<LineEndSize> {
        LineEndSize::ALL.into_iter().find(|s| s.ooxml() == name)
    }
}
